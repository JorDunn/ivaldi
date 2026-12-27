# Printers: finding and adding AirPrint printers

What was learned by experiment about AirPrint (driverless IPP) printers on a system with
systemd-networkd and no NetworkManager. The printers page is built on these answers.

## Summary

| Question | Answer |
|---|---|
| Does CUPS find the printer with Avahi? | Yes. Adding and printing also need `nss-mdns`. |
| Does CUPS find it with systemd-resolved multicast DNS and no Avahi? | No. |
| Do the two conflict? | Yes, when resolved answers on the link: the host is renamed. |
| What adds it without a driver? | `lpadmin -m everywhere`, or `addPrinter(..., ppdname="everywhere")`. |
| What if the user has already printed to it? | A temporary queue has its name. Delete it first, unless it has jobs. |
| Who may add it? | CUPS administrators (`wheel` on Arch). Others can only make a temporary queue. |

## Test setup

Two virtual machines on a private link: `printer` (`192.168.77.2`) runs `ippeveprinter`, the
test printer from CUPS, and `client` (`192.168.77.1`) is the system under test. Each also has
a user-mode network card for SSH from the host, which is left without a default route once
the packages are installed. No root on the host is needed, and nothing touches a real network
or printer.

### Versions

| Item | Version |
|---|---|
| Host QEMU | 11.2.0, with KVM |
| Guest image | Arch Linux cloud image, SHA-256 `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29`, then `pacman -Syu` |
| `linux` | 7.3.11.arch1-2 |
| `systemd` | 263-1 |
| `cups`, `libcups` | 2:2.4.21-1 |
| `cups-filters` | 2.0.1-3 |
| `libcupsfilters`, `libppd` | 2.2.1.r108.g3bf18925-1, 2.1.1-2 |
| `avahi` | 1:0.9rc5-2 |
| `nss-mdns` | 0.15.1-3 |
| `python`, `python-pycups` | 3.14.10-1, 2.0.4-5 |
| `cups-pk-helper`, `polkit` | 0.2.7-2, 128-2 |

`cups-browsed` was not installed in any experiment.

### Host scripts

The host needs `qemu-system-x86_64`, `qemu-img`, `xorriso`, `curl` and `ssh`. Save the
scripts in this document into one new, empty folder and run them from there. Each script is
named by the line above it.

`setup.sh` downloads the image, checks it, and makes the disks, the SSH key and the
cloud-init seeds. The `latest` image moves on; for the exact image above, take it from the
dated folders under <https://geo.mirror.pkgbuild.com/images/>.

```sh
#!/bin/sh
set -eu
cd "$(dirname "$0")"
url=https://geo.mirror.pkgbuild.com/images/latest/Arch-Linux-x86_64-cloudimg.qcow2
curl -sSfLO --max-time 60 "$url.SHA256"
curl -sSfLO --max-time 900 "$url"
sha256sum -c Arch-Linux-x86_64-cloudimg.qcow2.SHA256
ssh-keygen -q -t ed25519 -N '' -f key
for name in printer client; do
  mkdir "seed-$name"
  printf 'instance-id: %s\nlocal-hostname: %s\n' "$name" "$name" > "seed-$name/meta-data"
  printf '#cloud-config\ndisable_root: false\nusers:\n  - name: root\n    ssh_authorized_keys:\n      - %s\n' \
    "$(cat key.pub)" > "seed-$name/user-data"
  xorriso -as genisoimage -quiet -volid cidata -joliet -rock -o "seed-$name.iso" "seed-$name"
  qemu-img create -q -f qcow2 -F qcow2 -b "$PWD/Arch-Linux-x86_64-cloudimg.qcow2" "$name.qcow2" 12G
done
```

`start.sh` starts one machine and records its process ID. Start `printer` first, because it
listens for the private link.

```sh
#!/bin/sh
# Usage: start.sh printer|client
D=$(cd "$(dirname "$0")" && pwd)
case $1 in
  printer) port=2241 id=02 lan=listen=127.0.0.1:2250 ;;
  client) port=2242 id=01 lan=connect=127.0.0.1:2250 ;;
esac
qemu-system-x86_64 -enable-kvm -cpu host -m 2048 -smp 2 -display none \
  -drive "file=$D/$1.qcow2,if=virtio" \
  -drive "file=$D/seed-$1.iso,format=raw,if=virtio,readonly=on" \
  -netdev "user,id=out,hostfwd=tcp:127.0.0.1:$port-:22" \
  -device "virtio-net-pci,netdev=out,mac=52:54:00:00:01:$id" \
  -netdev "socket,id=lan,$lan" \
  -device "virtio-net-pci,netdev=lan,mac=52:54:00:00:02:$id" \
  -serial "file:$D/$1.console" -daemonize -pidfile "$D/$1.pid"
```

`vm.sh` runs a command in a machine, using only the key made above.

```sh
#!/bin/sh
# Usage: vm.sh printer|client [command...]
D=$(cd "$(dirname "$0")" && pwd)
case $1 in printer) port=2241 ;; client) port=2242 ;; esac
shift
exec ssh -F none -i "$D/key" -o IdentitiesOnly=yes -o IdentityAgent=none \
  -o UserKnownHostsFile="$D/known_hosts" -o StrictHostKeyChecking=accept-new \
  -o ConnectTimeout=5 -o LogLevel=ERROR -p "$port" root@127.0.0.1 "$@"
```

`wait.sh` waits until a machine answers, for three minutes at most.

```sh
#!/bin/sh
# Usage: wait.sh printer|client
for _ in $(seq 36); do
  "$(dirname "$0")/vm.sh" "$1" true 2>/dev/null && exit 0
  sleep 5
done
echo "$1 did not answer" >&2
exit 1
```

### Guest setup

`guest.sh` runs once in each machine. It installs the packages, gives the private link a
fixed address, takes the default route away from the other card, and makes the machine
reachable again after a reboot. The cloud image starts `sshd` only through cloud-init, and
`systemd-time-wait-sync` would hold the boot without internet access.

```sh
#!/bin/sh
# Usage: guest.sh printer|client
set -eu
packages="cups avahi"
[ "$1" = client ] && packages="$packages nss-mdns python-pycups cups-pk-helper polkit"
cloud-init status --wait >/dev/null || true
# shellcheck disable=SC2086
timeout 600 pacman -Syu --noconfirm --needed $packages >/root/pacman.log 2>&1
address=192.168.77.1
[ "$1" = printer ] && address=192.168.77.2
printf '[Match]\nName=eth0\n[Network]\nDHCP=ipv4\nLinkLocalAddressing=no\n[DHCPv4]\nUseGateway=no\nUseRoutes=no\nUseDNS=no\n' \
  >/etc/systemd/network/05-management.network
printf '[Match]\nName=eth1\n[Network]\nAddress=%s/24\nLinkLocalAddressing=ipv4\n' "$address" \
  >/etc/systemd/network/06-lan.network
mkdir -p /etc/systemd/resolved.conf.d
touch /etc/cloud/cloud-init.disabled
systemctl mask systemd-time-wait-sync.service
systemctl enable sshd.service
if [ "$1" = printer ]; then
  printf '[Resolve]\nMulticastDNS=no\nLLMNR=no\n' >/etc/systemd/resolved.conf.d/mdns.conf
  cat >/etc/systemd/system/testprinter.service <<'EOF'
[Unit]
After=avahi-daemon.service network-online.target
Wants=avahi-daemon.service network-online.target

[Service]
StateDirectory=testprinter
ExecStart=/usr/bin/ippeveprinter -vv -k -d /var/lib/testprinter -p 8631 -r _universal -f application/pdf,image/urf,image/pwg-raster,image/jpeg -M Midgard -m "Test Printer" "Midgard Test Printer"

[Install]
WantedBy=multi-user.target
EOF
  systemctl enable avahi-daemon.service testprinter.service
else
  cp /etc/nsswitch.conf /root/nsswitch.orig
  systemctl enable cups.socket cups.service
  useradd -m alice
  useradd -m -G wheel bob
  useradd -m -G cups carol
fi
systemctl reboot
```

`state.sh` runs in `client`. It removes every queue, sets who does multicast DNS and how
`.local` names are resolved, and reboots, so each experiment starts from a clean boot.

```sh
#!/bin/sh
# Usage: state.sh AVAHI RESOLVED NSS
#   AVAHI     on | off (off masks the daemon and its socket)
#   RESOLVED  yes | resolve | no | default (MulticastDNS= globally and on eth1)
#   NSS       on | off (on adds nss-mdns to the hosts line)
set -eu
lpstat -v 2>/dev/null | sed -n 's/^device for \([^:]*\):.*/\1/p' |
  while read -r queue; do lpadmin -x "$queue"; done
if [ "$1" = on ]; then
  systemctl unmask avahi-daemon.service avahi-daemon.socket
  systemctl enable avahi-daemon.service avahi-daemon.socket
else
  systemctl disable avahi-daemon.service avahi-daemon.socket
  systemctl mask avahi-daemon.service avahi-daemon.socket
fi
sed -i '/^MulticastDNS=/d' /etc/systemd/network/06-lan.network
if [ "$2" = default ]; then
  rm -f /etc/systemd/resolved.conf.d/mdns.conf
else
  printf '[Resolve]\nMulticastDNS=%s\n' "$2" >/etc/systemd/resolved.conf.d/mdns.conf
  sed -i "/^LinkLocalAddressing=/a MulticastDNS=$2" /etc/systemd/network/06-lan.network
fi
cp /root/nsswitch.orig /etc/nsswitch.conf
if [ "$3" = on ]; then
  sed -i 's/^hosts: mymachines /&mdns_minimal [NOTFOUND=return] /' /etc/nsswitch.conf
fi
systemctl reboot
```

`set-state.sh` calls it from the host and waits for the machine to come back.

```sh
#!/bin/sh
# Usage: set-state.sh AVAHI RESOLVED NSS
D=$(cd "$(dirname "$0")" && pwd)
"$D/vm.sh" client "sh -s -- $*" <"$D/state.sh" || true
sleep 20
"$D/wait.sh" client
sleep 20
```

Build the two machines:

```sh
chmod +x ./*.sh
./setup.sh
for name in printer client; do ./start.sh "$name"; ./wait.sh "$name"; done
for name in printer client; do ./vm.sh "$name" "sh -s -- $name" <guest.sh || true; done
sleep 30
./wait.sh printer && ./wait.sh client
```

When all the experiments are done, stop the two machines and delete the folder:

```sh
kill "$(cat printer.pid)" "$(cat client.pid)"
```

## Experiment 1: discovery with Avahi

Setup: `systemd-networkd`, Avahi running, resolved with `MulticastDNS=no`.

`exp1.sh`, run in `client`:

```sh
#!/bin/sh
getent hosts printer.local; echo "getent rc=$?"
timeout 30 ippfind
timeout 30 ippfind _ipp._tcp,_universal
timeout 60 lpinfo -v
timeout 30 lpstat -e
timeout 30 driverless
runuser -u alice -- python3 -c '
import cups
for key, dest in cups.Connection().getDests().items():
    print(key, dest.options.get("device-uri"))'
timeout 90 lp -d Midgard_Test_Printer /usr/share/cups/data/testprint; echo "lp rc=$?"
for uri in 'ipps://Midgard%20Test%20Printer._ipps._tcp.local/' ipp://printer.local:8631/ipp/print; do
  timeout 90 lpadmin -p probe -E -v "$uri" -m everywhere; echo "lpadmin rc=$?"
done
lpstat -v
grep '^E' /var/log/cups/error_log | tail -3
```

Run it without and then with `nss-mdns`:

```sh
./set-state.sh on no off && ./vm.sh client sh -s <exp1.sh
./set-state.sh on no on && ./vm.sh client sh -s <exp1.sh
```

Result: **the printer is found**, with or without `nss-mdns`.

- `ippfind` prints `ipp://printer.local:8631/ipp/print`, also for the AirPrint subtype
  `_universal`.
- `lpinfo -v`, as root, lists
  `dnssd://Midgard%20Test%20Printer._printer._tcp.local/` and
  `ipps://Midgard%20Test%20Printer._ipps._tcp.local/`.
- `lpstat -e` and `getDests()` show `Midgard_Test_Printer` before any queue exists.
  `driverless` prints the `ipps://` URI.

**Without `nss-mdns` the printer cannot be used.** `getent hosts printer.local` fails, `lp`
says `lp: No such file or directory`, both `lpadmin` commands fail, and CUPS logs
`Unable to connect to printer.local:8631: Temporary failure in name resolution`. No queue is
left behind. With `mdns_minimal` on the `hosts:` line, all of these succeed.

## Experiment 2: discovery with systemd-resolved and no Avahi

Setup: Avahi masked, `MulticastDNS=yes` globally and on the link, the shipped `hosts:` line
(which has `resolve`).

`exp2.sh`, run in `client`:

```sh
#!/bin/sh
systemctl is-active avahi-daemon
resolvectl mdns
resolvectl query printer.local
resolvectl service 'Midgard Test Printer' _ipps._tcp local
getent hosts printer.local
timeout 10 varlinkctl call --more /run/systemd/resolve/io.systemd.Resolve \
  io.systemd.Resolve.BrowseServices \
  "{\"domain\":\"local\",\"type\":\"_ipp._tcp\",\"ifindex\":$(cat /sys/class/net/eth1/ifindex),\"flags\":0}"
timeout 30 ippfind; echo "ippfind rc=$?"
timeout 60 lpinfo -v
timeout 30 lpstat -e
timeout 30 driverless
timeout 90 lpadmin -p byservice -E -v 'ipps://Midgard%20Test%20Printer._ipps._tcp.local/' -m everywhere
timeout 90 lpadmin -p byname -E -v ipp://printer.local:8631/ipp/print -m everywhere; echo "rc=$?"
lp -d byname /usr/share/cups/data/testprint
sleep 20
lpstat -W completed -o byname
```

```sh
./set-state.sh off yes off && ./vm.sh client sh -s <exp2.sh
./vm.sh printer ls -v /var/lib/testprinter
```

Result: **the printer is not found by CUPS.**

- resolved itself works: it resolves `printer.local` and the service, and its Varlink
  `BrowseServices` call reports `Midgard Test Printer` as added. The call keeps running
  until `timeout` ends it. `resolvectl` 263 has no browse command.
- CUPS does not use any of that. `ippfind` says
  `Unable to use Bonjour: Daemon not running`, `lpinfo -v` lists only the bare backends,
  `lpstat -e` is empty and `driverless` fails.
- A queue made by hand with the host name works, and its test page reaches the printer. A
  queue with the service URI fails with `Couldn't resolve mDNS URI`.

## Experiment 3: Avahi and systemd-resolved together

`exp3.sh`, run in `client` after a clean boot:

```sh
#!/bin/sh
resolvectl mdns
ss -ulnp | grep 5353
journalctl -b -u avahi-daemon --no-pager | grep -iE 'another|conflict|startup complete'
found=0
for _ in $(seq 10); do timeout 20 ippfind -T 5 >/dev/null && found=$((found + 1)); done
echo "found $found/10"
timeout 90 lpadmin -p both -E -v 'ipps://Midgard%20Test%20Printer._ipps._tcp.local/' -m everywhere; echo "rc=$?"
lp -d both /usr/share/cups/data/testprint
sleep 30
lpstat -W completed -o both
```

```sh
for resolved in yes yes yes resolve default no; do
  ./set-state.sh on "$resolved" on && ./vm.sh client sh -s <exp3.sh
  if [ "$resolved" = yes ]; then
    ./vm.sh printer 'resolvectl flush-caches
      timeout 10 avahi-resolve -4 -n client.local
      timeout 10 avahi-resolve -4 -n client-2.local'
  fi
done
./set-state.sh on yes on && ./vm.sh client 'systemctl restart systemd-resolved; sleep 10
  journalctl -b -u systemd-resolved --no-pager | grep "another mDNS"'
```

`default` is what Arch does with no configuration: resolved has multicast DNS on globally,
and `systemd-networkd` leaves it off on each link.

Result: **they conflict.** Both daemons bind UDP port 5353.

| resolved `MulticastDNS=` | Avahi logs | Host name | Printer found |
|---|---|---|---|
| `yes` on the link | `Detected another IPv4 mDNS stack`, then `Host name conflict` | Renamed to `client-2.local` | 10/10 |
| `resolve` | `Detected another ... mDNS stack` | Kept | 10/10 |
| `default` | `Detected another ... mDNS stack` | Kept | 10/10 |
| `no` | Neither | Kept | 10/10 |

With `yes`, resolved and Avahi both answer for `client.local`. Avahi takes the other answer
for another host and renames itself, on all three boots with `yes` in the loop. From
`printer`, both `client.local` and `client-2.local` then resolve to the client. The other
settings kept the name. Restarting resolved while Avahi runs also logs
`There appears to be another mDNS responder running`. Adding and printing still worked.

## Experiment 4: adding the printer without a driver

Setup: `./set-state.sh on no on`.

`create_local.py` sends the IPP operation `CUPS-Create-Local-Printer`, which pycups does not
offer. Copy it into the machine with
`./vm.sh client 'cat >/usr/local/bin/create_local.py' <create_local.py`.

```python
"""Send CUPS-Create-Local-Printer over the CUPS socket. Arguments: NAME DEVICE_URI."""

import http.client
import socket
import struct
import sys


class UnixConnection(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(60)
        self.sock.connect("/run/cups/cups.sock")


def attr(tag, name, value):
    name, value = name.encode(), value.encode()
    return struct.pack(">BH", tag, len(name)) + name + struct.pack(">H", len(value)) + value


name, device = sys.argv[1:]
body = (
    struct.pack(">BBHI", 2, 0, 0x4028, 1)  # IPP 2.0, CUPS-Create-Local-Printer
    + b"\x01"
    + attr(0x47, "attributes-charset", "utf-8")
    + attr(0x48, "attributes-natural-language", "en")
    + attr(0x45, "printer-uri", "ipp://localhost/")
    + b"\x04"
    + attr(0x42, "printer-name", name)
    + attr(0x45, "device-uri", device)
    + b"\x03"
)
conn = UnixConnection("localhost")
conn.request("POST", "/", body, {"Content-Type": "application/ipp"})
data = conn.getresponse().read()
print("IPP status", hex(struct.unpack(">H", data[2:4])[0]))
```

`exp4.sh`, run in `client`. It takes about six minutes, mostly waiting for a temporary queue
to expire.

```sh
#!/bin/sh
cd /tmp || exit
uri='ipps://Midgard%20Test%20Printer._ipps._tcp.local/'
page=/usr/share/cups/data/default-testpage.pdf

echo '--- lpadmin'
lpadmin -p byadmin -E -v "$uri" -m everywhere; lp -d byadmin "$page"; sleep 20
lpstat -W completed -o byadmin

echo '--- pycups, with the URI that getDests() reports and the CUPS test page'
python3 - <<'EOF'
import time, cups
c = cups.Connection()
found = c.getDests()[("Midgard_Test_Printer", None)].options["device-uri"]
print(found)
c.addPrinter("bypycups", device=found, ppdname="everywhere")
c.enablePrinter("bypycups")
c.acceptJobs("bypycups")
job = c.printTestPage("bypycups")
time.sleep(40)
print(job, c.getJobAttributes(job)["job-state-reasons"])
EOF

echo '--- cups-pk-helper, run as root'
helper='busctl call org.opensuse.CupsPkHelper.Mechanism / org.opensuse.CupsPkHelper.Mechanism'
$helper PrinterAdd sssss byhelper "$uri" everywhere '' ''
$helper PrinterSetEnabled sb byhelper true
lp -d byhelper "$page"
$helper PrinterSetAcceptJobs sbs byhelper true ''
lp -d byhelper "$page"

echo '--- temporary queue'
python3 /usr/local/bin/create_local.py temporary "$uri"; sleep 5
lpstat -v temporary; lpoptions -p temporary | grep -o 'printer-is-temporary=[a-z]*'
lp -d temporary "$page"; sleep 40
lpstat -W completed -o temporary
lpadmin -p temporary -o printer-is-temporary=false
systemctl restart cups; sleep 5; lpstat -v temporary

echo '--- lifetime of a temporary queue'
lpadmin -x temporary
python3 /usr/local/bin/create_local.py temporary "$uri"; date +%T
for _ in $(seq 18); do sleep 30; lpstat -v temporary >/dev/null 2>&1 || break; done
date +%T; lpstat -v

echo '--- the option alone, for a name that does not exist'
lpadmin -p missing -o printer-is-temporary=false; lpstat -v missing; lpadmin -x missing
```

```sh
./vm.sh client sh -s <exp4.sh
./vm.sh printer ls -v /var/lib/testprinter
```

Result: **the printer is added with no driver, and the test page prints.** Each job arrived
as a PDF in the test printer's folder.

Each permanent way below used a name that no queue had. For a name that a temporary queue
has, see experiment 6.

| Way | Result |
|---|---|
| `lpadmin -p NAME -E -v URI -m everywhere` | Permanent queue, prints |
| pycups `addPrinter(NAME, device=URI, ppdname="everywhere")`, `enablePrinter`, `acceptJobs` | Permanent queue; `printTestPage` ends `job-completed-successfully` |
| cups-pk-helper `PrinterAdd` with `everywhere` | Permanent queue; refuses jobs until `PrinterSetAcceptJobs` is called too |
| `lp -d Midgard_Test_Printer` (experiment 1), or `CUPS-Create-Local-Printer` | Temporary queue, prints |

A temporary queue (`printer-is-temporary=true`) was removed by CUPS about five minutes after
it was made and left unused. An administrator can keep it with
`-o printer-is-temporary=false`; it then survived a restart of CUPS. Do not run that command
for a name that does not exist: `lpadmin` creates a queue that prints to `/dev/null`.

## Experiment 5: adding as an ordinary user

Setup: `./set-state.sh on no on`. `alice` is in no extra group, `bob` is in `wheel` and
`carol` is in `cups`. The shipped `cups-files.conf` has `SystemGroup sys root wheel` and
`PeerCred on`; the shipped `cupsd.conf` requires `@SYSTEM` to add, change or delete a
printer and to list devices.

`probe.py`, copied with `./vm.sh client 'cat >/usr/local/bin/probe.py' <probe.py`:

```python
import getpass

import cups

cups.setUser(getpass.getuser())
cups.setPasswordCB(lambda prompt: None)  # Never prompt: show what is refused.
URI = "ipps://Midgard%20Test%20Printer._ipps._tcp.local/"


def attempt(label, call):
    try:
        print(f"{label}: ok {call()!r}"[:200])
    except (cups.IPPError, cups.HTTPError, RuntimeError) as error:
        print(f"{label}: refused {error!r}")


c = cups.Connection()
attempt("getPrinters", lambda: sorted(c.getPrinters()))
attempt("getDests", lambda: sorted(str(key[0]) for key in c.getDests()))
attempt("getDevices", lambda: sorted(c.getDevices(include_schemes=["dnssd"])))
attempt("addPrinter", lambda: c.addPrinter("byuser", device=URI, ppdname="everywhere"))
attempt("enablePrinter", lambda: c.enablePrinter("byuser"))
attempt("acceptJobs", lambda: c.acceptJobs("byuser"))
attempt("setDefault", lambda: c.setDefault("byuser"))
attempt("deletePrinter", lambda: c.deletePrinter("byuser"))
```

`exp5.sh`, run in `client`, with `probe.py` and `create_local.py` copied in:

```sh
#!/bin/sh
cd /tmp || exit
uri='ipps://Midgard%20Test%20Printer._ipps._tcp.local/'
for user in alice bob carol; do
  echo "=== $user"; runuser -u "$user" -- python3 /usr/local/bin/probe.py
done

echo '=== alice, command line'
runuser -u alice -- setsid -w lpinfo -v </dev/null
runuser -u alice -- setsid -w lpadmin -p byuser -E -v "$uri" -m everywhere </dev/null
runuser -u alice -- lpstat -e
runuser -u alice -- lp -d Midgard_Test_Printer /usr/share/cups/data/testprint

echo '=== temporary queue'
runuser -u alice -- python3 /usr/local/bin/create_local.py temporary "$uri"; sleep 5
runuser -u alice -- setsid -w lpadmin -p temporary -o printer-is-temporary=false </dev/null
echo "alice keeps it: rc=$?"

echo '=== CUPS-Create-Local-Printer over TCP'
cat >create.test <<EOF
{
  OPERATION CUPS-Create-Local-Printer
  GROUP operation-attributes-tag
  ATTR charset attributes-charset utf-8
  ATTR naturalLanguage attributes-natural-language en
  ATTR uri printer-uri ipp://localhost/
  GROUP printer-attributes-tag
  ATTR name printer-name overtcp
  ATTR uri device-uri "$uri"
  STATUS successful-ok
}
EOF
chmod 644 create.test
runuser -u alice -- ipptool -tv ipp://localhost/ "$PWD/create.test" | grep status

echo '=== bob over TCP instead of the socket'
runuser -u bob -- setsid -w timeout 30 lpadmin -h localhost:631 -p overtcp -E \
  -v ipp://printer.local:8631/ipp/print -m everywhere </dev/null

echo '=== polkit, through cups-pk-helper'
helper='busctl call org.opensuse.CupsPkHelper.Mechanism / org.opensuse.CupsPkHelper.Mechanism'
for user in alice bob; do
  runuser -u "$user" -- $helper PrinterAdd sssss bypolkit "$uri" everywhere '' ''
done
groupadd -f printadm; usermod -aG printadm alice
cat >/etc/polkit-1/rules.d/49-test-printers.rules <<'EOF'
polkit.addRule(function(action, subject) {
    if (action.id.indexOf("org.opensuse.cupspkhelper.mechanism.") == 0 &&
            subject.isInGroup("printadm")) {
        return polkit.Result.YES;
    }
});
EOF
sleep 3
runuser -u alice -- $helper PrinterAdd sssss bypolkit "$uri" everywhere '' ''
lpstat -v bypolkit
runuser -u alice -- $helper PrinterDelete s bypolkit
rm /etc/polkit-1/rules.d/49-test-printers.rules
```

```sh
./set-state.sh on no on
./vm.sh client 'cat >/usr/local/bin/probe.py' <probe.py
./vm.sh client 'cat >/usr/local/bin/create_local.py' <create_local.py
./vm.sh client sh -s <exp5.sh
```

Result:

| Action | `alice`, `carol` | `bob` (`wheel`) |
|---|---|---|
| List queues and discovered printers (`getPrinters`, `getDests`, `lpstat -e`) | Allowed | Allowed |
| List devices (`getDevices`, `lpinfo -v`) | `Forbidden` | Allowed |
| Add, enable, accept jobs, set the server default, delete | `Forbidden` | Allowed, **no password** |

The command line rows were run for `alice` only.

- `alice` **can print to a discovered printer**, and can make a temporary queue over the
  CUPS socket. She cannot keep it (`Forbidden`). Over TCP to `localhost:631`,
  `CUPS-Create-Local-Printer` is refused with `Only local users can create a local printer`.
- **The `cups` group grants nothing.** The groups that count are those in `SystemGroup`.
- `bob` needs no password only over the CUPS socket, where `PeerCred` identifies him. Over
  TCP he gets `Unauthorized`.
- **polkit plays no part in CUPS itself.** It applies only through cups-pk-helper, which
  runs as root and asks polkit. Without a rule it refused both `alice` and `bob` with
  `Not Authorized for action: org.opensuse.cupspkhelper.mechanism.printer-remote-edit`.
  With the rule, `alice` added and deleted the queue.

Not run: a password prompt from a graphical polkit agent. The machines have no graphical
session, so cups-pk-helper's `auth_admin` and `auth_admin_keep` defaults were only seen to
refuse.

## Experiment 6: adding when a temporary queue has the name

Printing to a discovered printer leaves a temporary queue with the printer's name, so a user
who has printed once and then adds the printer meets that queue.

Setup: `./set-state.sh on no on`.

`add_printer.py` is the recommended way to add, copied with
`./vm.sh client 'cat >/usr/local/bin/add_printer.py' <add_printer.py`:

```python
"""Add a permanent driverless queue. Arguments: NAME DISCOVERED_NAME."""

import sys

import cups


def temporary(connection, name):
    """Say whether the queue is temporary, or None if there is no such queue."""
    try:
        found = connection.getPrinterAttributes(
            name, requested_attributes=["printer-is-temporary"]
        )
    except cups.IPPError as error:
        if error.args[0] != cups.IPP_NOT_FOUND:
            raise
        return None
    return found["printer-is-temporary"]


def waiting_jobs(connection, name):
    """List the unfinished jobs of every user on the queue."""
    jobs = connection.getJobs(
        which_jobs="not-completed",
        my_jobs=False,
        requested_attributes=["job-id", "job-printer-uri"],
    )
    return [
        number
        for number, job in jobs.items()
        if job["job-printer-uri"].rsplit("/", 1)[-1].casefold() == name.casefold()
    ]


def add(connection, name, discovered):
    device = connection.getDests()[(discovered, None)].options["device-uri"]
    state = temporary(connection, name)
    if state is False:
        sys.exit(f"refused: a queue called {name} already exists")
    if state:
        if jobs := waiting_jobs(connection, name):
            sys.exit(f"refused: jobs {jobs} are waiting on {name}")
        connection.deletePrinter(name)
    connection.addPrinter(name, device=device, ppdname="everywhere")
    connection.enablePrinter(name)
    connection.acceptJobs(name)
    if temporary(connection, name) is not False:
        sys.exit(f"failed: {name} is still temporary")
    print(f"added {name}")


cups.setPasswordCB(lambda prompt: None)
add(cups.Connection(), *sys.argv[1:])
```

`exp6.sh`, run in `client`. It takes about 15 minutes, mostly waiting to see which queues
CUPS removes.

```sh
#!/bin/sh
cd /tmp || exit
name=Midgard_Test_Printer
page=/usr/share/cups/data/testprint
temp() { lpoptions -p "$1" | grep -o 'printer-is-temporary=[a-z]*'; }
print_as_alice() { runuser -u alice -- lp -d "$name" "$@" "$page"; }
add() { runuser -u bob -- python3 /usr/local/bin/add_printer.py "$@"; }
reset() { for queue in "$name" Kept; do lpadmin -x "$queue" 2>/dev/null; done; }
watch() {
  date +%T
  for _ in $(seq 13); do sleep 30; lpstat -v "$name" >/dev/null 2>&1 || break; done
  date +%T; lpstat -v
}

echo '=== 1: the three calls alone, over a temporary queue'
reset; print_as_alice; sleep 40; temp "$name"
runuser -u bob -- python3 - "$name" <<'EOF'
import sys, cups
c = cups.Connection()
device = c.getDests()[(sys.argv[1], None)].options["device-uri"]
c.addPrinter(sys.argv[1], device=device, ppdname="everywhere")
c.enablePrinter(sys.argv[1])
c.acceptJobs(sys.argv[1])
print("all three calls succeeded")
EOF
temp "$name"; watch

echo '=== 2: add_printer.py over an idle temporary queue'
reset; print_as_alice; sleep 40; temp "$name"
add "$name" "$name"; temp "$name"; watch

echo '=== 3: add_printer.py while a job waits on the temporary queue'
reset; print_as_alice; sleep 40
print_as_alice -o job-hold-until=indefinite
add "$name" "$name"; echo "rc=$?"
add Kept "$name"; temp Kept; temp "$name"; lpstat -o "$name"

echo '=== 4: deleting a queue with a waiting job'
job=$(lpstat -o "$name" | awk 'NR == 1 {sub(/.*-/, "", $1); print $1}')
lpadmin -x "$name"; lpstat -W all -o "$name"
ipptool -tv "ipp://localhost/jobs/$job" get-job-attributes.test | grep -E 'status-code|job-state '
reset
```

`exp6-sent.sh`, run in `client`, deletes a queue right after a job is sent to it:

```sh
#!/bin/sh
name=Midgard_Test_Printer
runuser -u alice -- lp -d "$name" /usr/share/cups/data/testprint
lpadmin -x "$name"
sleep 30
lpstat -W all -o
grep 'Unable to queue job' /var/log/cups/error_log | tail -1
```

```sh
./vm.sh client 'cat >/usr/local/bin/add_printer.py' <add_printer.py
./vm.sh client sh -s <exp6.sh
./vm.sh printer 'ls /var/lib/testprinter | wc -l'
./vm.sh client sh -s <exp6-sent.sh
./vm.sh printer 'ls /var/lib/testprinter | wc -l'
```

Result: **the three calls alone do not add a permanent queue when a temporary one has the
name.** They change the temporary queue and report success, and CUPS still removes it.

| Case | Result |
|---|---|
| 1: `addPrinter`, `enablePrinter`, `acceptJobs` over a temporary queue | All succeed; `printer-is-temporary=true`; queue gone about five minutes later |
| 2: `add_printer.py` over an idle temporary queue | `printer-is-temporary=false`; queue still there after more than six minutes |
| 3: `add_printer.py` while a job is held on the temporary queue | Refused, job kept; adding as `Kept` gives a permanent queue and leaves the job |
| 4: the queue with the held job deleted | The job is gone: `client-error-not-found`, not even in the history |
| `exp6-sent.sh`: the queue deleted right after `lp` | CUPS logs `Unable to queue job`; the printer's file count did not change |

So deleting the temporary queue loses its unfinished jobs, of every user, with no message to
them. `add_printer.py` looks for jobs first, but that does not close the gap:

- A job sent between the check and `deletePrinter` is lost, as `exp6-sent.sh` shows.
- A temporary queue made again between `deletePrinter` and `addPrinter` would be changed,
  not replaced. This was not reproduced; the last check in the script is there to report it.
- The waiting job tested was a held one. A job waiting for an unreachable printer was not
  tried.

## Starting CUPS from its socket

The other experiments enable `cups.service` too. This one shows what `cups.socket` does
alone.

`socket.sh`, run in `client`:

```sh
#!/bin/sh
systemctl is-active cups.socket cups.service cups.path
runuser -u alice -- lp -d Midgard_Test_Printer /usr/share/cups/data/testprint
sleep 40
systemctl is-active cups.service
lpstat -W completed -o Midgard_Test_Printer
```

```sh
./set-state.sh on no on
./vm.sh client 'systemctl disable cups.service cups.path cups.socket
  systemctl enable cups.socket; systemctl reboot' || true
sleep 20; ./wait.sh client; sleep 20
./vm.sh client sh -s <socket.sh
./vm.sh client 'systemctl enable cups.service cups.path'
```

Result: before printing, `cups.socket` was `active` and `cups.service` and `cups.path` were
`inactive`. `lp` started CUPS, and the job completed.

## Recommendations

### Discovery: rely on Avahi

CUPS finds printers only through Avahi. systemd-resolved cannot stand in for it.

A printers package needs:

- **Dependencies:** `cups` (which already pulls in `cups-filters` and `avahi` on Arch),
  `nss-mdns` and `python-pycups`. `cups-browsed` is not needed.
- **Enabled services:** `avahi-daemon.service` and `cups.socket`. The socket alone was
  enough to start CUPS ([Starting CUPS from its socket](#starting-cups-from-its-socket)).
- **Name resolution:** `mdns_minimal [NOTFOUND=return]` before `resolve` on the `hosts:`
  line of `/etc/nsswitch.conf`.
- **One multicast DNS responder:** `MulticastDNS=no` for systemd-resolved (`resolve` also
  kept the host name, but Avahi still warns). Never `yes` next to Avahi.

Enabling services and editing files in `/etc` need root, so the app does none of it. The
install instructions say what to do, and the page says when discovery or name resolution is
missing.

### Adding: pycups, authorised by CUPS

- **Interface:** `python-pycups` over the local CUPS socket. It passes names and addresses
  from the network as values, never through a shell.
- **Find:** `getDests()`, which works for every user. Do not use `getDevices()`, which only
  administrators may call.
- **Add,** as `add_printer.py` in experiment 6 does:
  1. Read `printer-is-temporary` for the chosen name. If a permanent queue has it, say that
     the name is taken; `addPrinter` would change that queue.
  2. If a temporary queue has it, list its unfinished jobs for all users. If there are any,
     do not delete it: ask the user to wait, or to pick another name. If there are none,
     `deletePrinter`.
  3. `addPrinter(name, device=uri, ppdname="everywhere")`, then `enablePrinter` and
     `acceptJobs`. The `uri` is the destination's `device-uri` option from `getDests()`, a
     `dnssd://` address that names the service and not the host's IP address.
  4. Read `printer-is-temporary` again, and report a failure unless it is false.
- **After a failed step,** delete the queue only if the add made it and it has no jobs.
  This cleanup was not tried.
- **Authorisation:** CUPS's own policy. A member of a `SystemGroup` group (`wheel` on Arch)
  adds with no password. For anyone else, show that adding needs an administrator and that
  membership of `wheel` allows it, and that printing to a discovered printer works without
  adding it.
- **Never let libcups prompt.** Set `cups.setPasswordCB` to a function that returns `None`;
  a plugin's standard input carries the plugin protocol.

cups-pk-helper is not recommended: it would add a dependency and need a polkit agent in the
session, and it refuses an administrator who CUPS would let through. It is the way to
change this if a password prompt for other users is wanted.

## Not covered

- A real printer, and any printer that needs a password or has no PDF input. The test
  printer advertises `application/pdf`, so no job was converted to PWG or Apple raster.
- A firewall between the hosts. Discovery uses UDP port 5353.
- Distributions other than Arch, whose CUPS policy and administrator groups differ.
- IPv6-only networks.
