# The network helper

Design and threat model of the small system service that saves network settings
for `ivaldi`. The service runs as root, so this design is approved before it is
built. **Nothing here is built yet.**

The user's pages (Wi-Fi, wired and IP, WireGuard, hotspot) run without extra
rights. They read state from systemd-networkd and iwd themselves. They call the
helper only to list, save or remove Midgard's own files in
`/etc/systemd/network`.

## Choices to approve

| # | Choice | Main alternative |
|---|---|---|
| 1 | Six narrow methods with typed arguments. No method takes a path, a file name, file text or a networkd key. | One general "write this file" method: smaller, but an authorized caller could then write anything networkd accepts. |
| 2 | One polkit action for each area. An active local user needs an administrator's password, kept for about five minutes. Everyone else is refused. | `auth_admin` (ask every time), or `auth_admin` for remote users in place of a refusal. |
| 3 | WireGuard keys are inside the `.netdev` file, mode `0640`, group `systemd-network`. | Separate key files, or encrypted credentials; see [Keys](#wireguard-keys). |
| 4 | WireGuard VPNs can be added and removed, not edited or switched off. To change one, remove it and add it again. | An edit method, which must handle "keep the old key". |
| 5 | The helper refuses to touch an interface that another file in `/etc` or `/run` already configures, or a Midgard file that someone edited by hand. | Overwrite after a warning. |
| 6 | The service runs as root, with one capability (`CAP_NET_ADMIN`). | A system user of its own; see [What is left](#what-risk-is-left), item 1. |
| 7 | After a hotspot has run, IPv4 forwarding stays on until the computer restarts. | The helper could switch it off, and could then break containers or virtual machines that need it. |

## Sources

-   **Man**: the manual pages installed with systemd 262.2-1, polkit 128-2 and
    iwd 3.12-2 on Arch Linux.
-   **Source**: the upstream source at the tags systemd `v262.2`, polkit `128`
    and iwd `3.12`.
-   **Tried**: seen on 2026-12-26 in a throwaway virtual machine with those same
    packages, Linux 7.3.9, and simulated wired and Wi-Fi devices. The host's
    network, `/etc` and polkit rules were not touched.

What was not checked is listed [at the end](#not-checked).

## The D-Bus interface

System bus. The bus name and interface are `io.nodetwo.Midgard.Network1`, and
the object is `/io/nodetwo/Midgard/Network1`, as libmidgard's `docs/NAMING.md`
asks. The bus starts the helper when it is called (through
`midgard-network.service`), and the helper exits after 60 idle seconds. It does
not run at boot.

| Method | Arguments in | Returns | Polkit action |
|---|---|---|---|
| `List` | none | `a(s(sass)(sass)asb)` wired, `a(ssasasa(ssasqb)b)` WireGuard, `s` hotspot interface or empty | `read` |
| `SetWired` | `s` interface, `(sass)` IPv4, `(sass)` IPv6, `as` DNS servers | none | `set-wired` |
| `RemoveWired` | `s` interface | none | `set-wired` |
| `AddWireGuard` | `s` name, `s` private key, `q` listen port, `as` addresses, `as` DNS servers, `a(sssasq)` peers | `s` interface | `set-wireguard` |
| `RemoveWireGuard` | `s` name | none | `set-wireguard` |
| `SetHotspot` | `s` interface, or empty to remove the hotspot's file | none | `set-hotspot` |

The structures:

-   **IPv4 and IPv6** `(sass)`: mode (`auto`, `manual` or `off`), addresses with
    a prefix length, gateway or empty. Only `manual` may have addresses and a
    gateway, and it needs at least one address.
-   **Peer in** `(sssasq)`: public key, preshared key or empty, endpoint or
    empty, allowed IPs, keepalive seconds (0 is off).
-   **Wired entry out**: interface, IPv4, IPv6, DNS servers, "edited by hand".
-   **WireGuard entry out**: name, interface, addresses, DNS servers, peers,
    "edited by hand". A peer out is `(ssasqb)`: public key, endpoint, allowed
    IPs, keepalive, and whether a preshared key is set. **No key that is secret
    is ever returned.**

An entry that was edited by hand comes back with its name and empty values.

### Errors

Names start with `io.nodetwo.Midgard.Network1.Error.`, except the first two. An
error text names the argument that is wrong. It never repeats a value.

| Error | Meaning | Methods |
|---|---|---|
| `org.freedesktop.DBus.Error.AccessDenied` | polkit refused, or the user closed the prompt | all |
| `org.freedesktop.DBus.Error.InteractiveAuthorizationRequired` | a password is needed, and the call did not allow a prompt | all |
| `InvalidValue` | an argument breaks a rule in [Checking values](#checking-values) | all but `List` |
| `NoSuchInterface`, `WrongInterfaceType` | the interface is missing, or is not wired (or not Wi-Fi, for the hotspot) | `SetWired`, `SetHotspot` |
| `ManagedElsewhere` | a file that is not Midgard's configures this interface | `SetWired`, `AddWireGuard` |
| `NotOurs` | a file with the right name lacks Midgard's mark, or is not a plain file | all but `List` |
| `EditedByHand` | a Midgard file was changed after the helper wrote it | all but `List` |
| `AlreadyExists`, `NotFound` | the VPN or its interface exists already; there is nothing to remove | `Add…`, `Remove…` |
| `Conflict` | a second VPN that takes all traffic | `AddWireGuard` |
| `Busy` | too many calls are waiting | all |
| `NetworkdUnavailable` | systemd-networkd is not running; nothing was written | all but `List` |
| `WriteFailed` | the file could not be written; nothing changed | all but `List` |
| `ApplyFailed` | networkd did not take the change; it was undone | all but `List` |
| `UndoFailed` | as above, and the undo failed too; the text names the files | all but `List` |

## Who may call what

The policy file is `io.nodetwo.Midgard.Network1.policy`. Each action name starts
with `io.nodetwo.Midgard.Network1.`.

| Action | Active local user | Inactive local user | Remote or any other |
|---|---|---|---|
| `read` | `yes` | `no` | `no` |
| `set-wired` | `auth_admin_keep` | `no` | `no` |
| `set-wireguard` | `auth_admin_keep` | `no` | `no` |
| `set-hotspot` | `auth_admin_keep` | `no` | `no` |

-   networkd's own actions use `auth_admin_keep` for an active user, and
    `auth_admin` for the others (its installed policy file). This design is
    stricter for the others: a remote administrator has `sudo`. A site can open
    it with a polkit rule.
-   `read` is an action because `List` shows VPN endpoints, and an ordinary user
    cannot read those from the `0640` file.
-   **"Kept"** means about five minutes, for the same action with *any* arguments
    (man `polkit(8)`). For a caller on the bus, polkit 128 keeps it for that
    process, and also for a sibling with the same user, parent, control group
    and terminal (source, `subject_equal_for_authz`).
-   **"Active local"** is wider than it sounds. A process outside any login
    session, such as a systemd user service, counts as part of the user's
    graphical session (source, `polkitbackendsessionmonitor-systemd.c`).
-   Root always passes: polkit does not ask for user 0 (source).

For every call the helper, in this order:

1.  checks the form of every argument, with no look at the system;
2.  asks polkit, with the caller's **unique bus name** as the subject. It never
    uses a process number, which can be reused. It lets polkit prompt only if the
    call's "allow interactive authorization" flag is set;
3.  takes a lock, so that changes happen one at a time;
4.  looks at the system and the files, makes the change, and replies.

Step 4 uses the copy of the arguments that step 1 checked. If the caller leaves
the bus during the prompt, the call is dropped. If polkit cannot be reached, the
answer is no. The prompt says which area changes, and the helper passes the
interface or VPN name to polkit as a detail. It never passes a key.

Each caller may have one call waiting, and all callers together 16.

The D-Bus policy file lets only root own the name. It lets any local user send
to the interface, because polkit makes the decision.

## The files

All are in `/etc/systemd/network`. The helper writes nowhere else.

| File | Holds | Owner | Mode | Polkit action | Name rule |
|---|---|---|---|---|---|
| `50-midgard-wired-<interface>.network` | addresses, gateway, DNS | `root:root` | `0644` | `set-wired` | interface rule below |
| `50-midgard-wg-<name>.netdev` | WireGuard keys and peers | `root:systemd-network` | `0640` | `set-wireguard` | VPN name rule below |
| `50-midgard-wg-<name>.network` | VPN addresses, DNS, routing rules | `root:root` | `0644` | `set-wireguard` | VPN name rule below |
| `50-midgard-hotspot.network` | addresses and sharing | `root:root` | `0644` | `set-hotspot` | fixed |
| `.midgard-new-<16 hex digits>` | a file being written, for a moment | `root:root`, then as its target | `0600`, then as its target | that of its target | random, made by the helper |

-   networkd must be able to read the `.netdev` file as user `systemd-network`.
    With `0600 root:root` it reported "Permission denied", yet the reload
    succeeded (tried).
-   `50` is below `70`, the limit that man `systemd.network(5)` advises, so these
    files win over the defaults in `/usr/lib`.
-   The first matching file in name order wins (same page). So a user's `10-…`
    file beats Midgard's, and Midgard's would beat a user's `60-…` file. The
    `ManagedElsewhere` check covers both cases.

The first line of each file is Midgard's mark:

```ini
# midgard-network 1 sha256=<digest of everything after this line>
```

### Never touching another file

The mark finds mistakes and hand edits. It is not a defence against root, who
can write any mark. The defences are:

1.  **No path comes from a caller.** The folder is fixed. The file name is built
    from a checked name that cannot hold `/`, and `.` and `..` are refused.
2.  **The folder is opened once, safely**: with `openat2` and
    `RESOLVE_NO_SYMLINKS`. It must be a real folder, owned by root, and not
    writable by group or others. If not, every change is refused. All later
    steps are relative to that open folder.
3.  **An existing target is checked before it is changed or removed.** It is
    opened with `O_NOFOLLOW` and `O_NONBLOCK`. It must be a plain file, owned by
    root, with one hard link, at most 64 KiB, and with a mark whose digest
    matches. If not, the answer is `NotOurs` or `EditedByHand`.
4.  **Writing never opens the target.** The text goes to a new temporary file
    (`O_CREAT|O_EXCL|O_NOFOLLOW`, `0600`), gets its group and mode, and is
    synced. A rename then puts it in place. A new file uses `RENAME_NOREPLACE`,
    so a file that appeared in the meantime is not overwritten. A rename or an
    unlink acts on a symbolic link itself, never on what it points to.
5.  **The service sees a read-only system**, apart from this folder.

`List` applies rule 3 too, and leaves out files that are not Midgard's. When it
starts, the helper removes temporary files of its own that a crash left behind.
Drop-in folders (`….network.d`) belong to others and are never touched.

## Checking values

**No text from the caller is copied to a file as it came.** Each value is parsed
to a type, and the helper writes the text of that type. Three kinds of value stay
text (interface name, VPN name, endpoint host), and their allowed characters
include no line break, space, `[`, `=`, `#`, `;`, `%`, `\`, quote or glob sign.
A line break, a `[section]` or a trailing backslash is what man
`systemd.syntax(7)` gives meaning to.

| Value | Rule |
|---|---|
| Interface | 1 to 15 of `A-Z a-z 0-9 . _ -`; starts with a letter or digit; not all digits; not `all` or `default`. It must exist. For wired, networkd's type is `ether` with no kind, so bridges and virtual devices are refused. For the hotspot, the type is `wlan`. |
| VPN name | 1 to 11 of `a-z 0-9 -`; starts with a letter or digit. The interface is `mwg-<name>`, at most 15 characters. |
| Mode | exactly `auto`, `manual` or `off`; not `off` for both families |
| Address | an IP address and prefix length of the right family; not multicast, loopback or unspecified (networkd reads `0.0.0.0/24` as "pick one"); prefix not 0; at most 8 for each family |
| Gateway | an IP address inside the subnet of one of the addresses, or an IPv6 link-local address |
| DNS server | an IP address only: no port, interface or server name; not multicast or unspecified; at most 8 |
| Private, preshared and public key | exactly 44 characters of Base64 that decode to 32 bytes and encode back to the same text; not all zero. So a key cannot start with `@`, which networkd reads as a credential name. |
| Listen port | 0 (automatic) to 65535 |
| Endpoint | an IPv4 address, an IPv6 address in brackets, or a host name of at most 253 characters (labels of 1 to 63 `A-Z a-z 0-9 -`), then `:` and a port from 1 to 65535 |
| Allowed IPs | addresses with a prefix length, 1 to 64 for each peer; bits after the prefix are cleared |
| Keepalive | 0 to 65535 |
| Peers | 1 to 16, each with a different public key |

`RemoveWired`, `RemoveWireGuard` and `SetHotspot` use the same name rules, except
that `RemoveWired` works for an interface that is not plugged in. `List` takes
no value.

As a second check, the helper reads the finished text back with a small strict
parser before it writes. The sections, keys and number of lines must be exactly
those it meant to write.

## WireGuard keys

-   **Received** as an argument of `AddWireGuard`, on the system bus. Only root
    may monitor that bus (installed `system.conf`), and root can read the file
    anyway. A page never puts a key on a command line. *Alternative:* pass a file
    descriptor, which keeps the key out of a bus capture made by root. It adds
    code that reads from a source the caller controls.
-   **Stored** only in the `.netdev` file, `0640 root:systemd-network`, as man
    `systemd.netdev(5)` advises for a key in the file. The temporary file is
    `0600` until its group is set. The key and the VPN's settings are thus one
    file: written, replaced and removed in one step.
-   **Never read back.** No method returns one. An ordinary user can read it from
    neither the file nor `networkctl cat`, and it is not in networkd's
    `DescribeLink` (tried).
-   **Never logged.** In the helper, keys have a type that prints as `[hidden]`
    and clears its memory when dropped. Message bodies are not logged, errors do
    not hold values, and core dumps are off. networkd's journal did not show the
    keys (tried), and its key parser does not print the value (source,
    `wireguard.c`).
-   **Removed** by `RemoveWireGuard`, which deletes the files and then the
    interface, so that the kernel drops the key too. networkd leaves the
    interface up when its file goes away (man `networkctl(1)`, and tried).
    Copies in backups, file system snapshots and freed disk blocks remain.

*Alternatives for storage.* Separate key files (`PrivateKeyFile=`) protect no
better, and add files to keep in step. Encrypted credentials are what the man
page recommends first. networkd imports them when its service starts, from
folders outside `/etc/systemd/network`, so each new VPN would need a write
elsewhere and a restart of networkd.

## Taking up and undoing a change

The helper calls `Reload` on `org.freedesktop.network1`, with automatic start
off, so that it never starts networkd on a system that does not use it. networkd
accepts the call from root without polkit (source; tried). A reload reads all
files again, and reconfigures only interfaces whose file changed.

**A good reply from `Reload` proves little.** networkd replies with success for a
broken file and for a file it cannot read (tried). So the helper looks at the
result, through `DescribeLink`:

| Method | Before the change | The change worked when, within 10 seconds |
|---|---|---|
| `SetWired` | the interface's `NetworkFile` is empty, in `/usr`, or Midgard's; if not, `ManagedElsewhere` | `NetworkFile` is Midgard's and the state is `configured`, or `configuring` when a mode is `auto` or there is no cable |
| `AddWireGuard` | no `.netdev` file with this name and no interface `mwg-<name>` exist | the interface exists, `NetDevFile` and `NetworkFile` are Midgard's, and the state is `configured` |
| `SetHotspot` | the interface is Wi-Fi | `Reload` succeeds. The file applies only in access point mode, so the page checks the rest after it starts the access point. |
| `RemoveWired`, `RemoveWireGuard` | the file is Midgard's | `Reload` succeeds and, for a VPN, the interface is gone |

If another file still wins after `SetWired` or `AddWireGuard`, the change is
undone and the error is `ManagedElsewhere`.

**Undo.** The helper keeps the old text in memory. On failure it puts the old
file back, or removes the new one, and reloads again. For a VPN it also deletes
the interface that the failed call made. The caller gets `ApplyFailed`, or
`UndoFailed` if this did not work.

**A crash halfway** leaves whole files, because each arrives by rename. A VPN's
`.network` file is written first and removed last. Alone, it matches no interface,
and `AddWireGuard` and `RemoveWireGuard` both accept it as a leftover. After a
crash, `List` shows the VPN only if its `.netdev` file exists.

**The helper cannot know that a valid setting is a wrong one**, such as a gateway
that does not answer. The page shows the real state, and the user changes it or
goes back with `RemoveWired`.

## From the pages to the methods

| Page | The user wants | Calls |
|---|---|---|
| Wired and IP | see state, addresses, gateway, DNS | networkd's `DescribeLink` for the real state; `List` for what Midgard saved |
| | automatic addresses | `SetWired`, mode `auto`: `DHCP=`, `IPv6AcceptRA=` |
| | fixed addresses | `SetWired`, mode `manual`: `Address=`, `Gateway=` |
| | own DNS servers | `SetWired`, DNS list: `DNS=`, and `UseDNS=no` for DHCP and router advertisements, so that only these servers are used |
| | the system's default again | `RemoveWired` |
| WireGuard | list | `List`, and `DescribeLink` for state |
| | add by hand or import | `AddWireGuard`. The page reads the imported file. It reports what has no argument here (`PostUp`, `Table`, `MTU` and so on) and never runs it. |
| | remove | `RemoveWireGuard` |
| Hotspot | start | `SetHotspot(interface)`, then on iwd: set the device's mode to `ap`, and `AccessPoint.Start(name, passphrase)` |
| | stop, or a start that failed | on iwd: `AccessPoint.Stop`, then `SetHotspot("")`, then the old mode |
| Wi-Fi | join, forget | none: iwd does this |

The hotspot's name and passphrase go to iwd only. The helper never sees them.

**Hotspot file.** It matches the interface name and `WLANInterfaceType=ap`. It
sets `Address=0.0.0.0/24` (networkd picks a free private subnet), `DHCPServer=yes`
and `IPMasquerade=ipv4`. With iwd's `Start`, networkd applied it and gave the
interface an address (tried). It is IPv4 only, because IPv6 sharing changes how
other interfaces accept router advertisements (man `systemd.network(5)`).

**VPN that takes all traffic.** If a peer's allowed IPs have a prefix shorter
than 8, the helper adds a `FirewallMark=`, a `RouteTable=` of its own and two
`[RoutingPolicyRule]` sections for that family, and `Domains=~.` if DNS servers
are given. Other traffic then goes into the tunnel, and the tunnel's own packets
do not (tried for `0.0.0.0/0` and `::/0`). Only one such VPN can exist. For other
VPNs, `RouteTable=main` adds plain routes.

**Not covered:**

-   IP settings for Wi-Fi. A joined network gets an address only if iwd's
    `EnableNetworkConfiguration` is on, or if a `.network` file for Wi-Fi exists.
    The system's administrator or package decides that today.
-   Wi-Fi networks that need a file in `/var/lib/iwd`, such as 802.1X.
-   Switching a VPN off without removing it.

## The service

`midgard-network.service` starts `/usr/lib/ivaldi/ivaldi-network-helper`, with:

```ini
Type=dbus
BusName=io.nodetwo.Midgard.Network1
SupplementaryGroups=systemd-network
CapabilityBoundingSet=CAP_NET_ADMIN
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths=/etc/systemd/network
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectProc=invisible
ProtectKernelModules=yes
ProtectKernelTunables=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_UNIX AF_NETLINK
RestrictNamespaces=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
UMask=0077
LimitCORE=0
```

`CAP_NET_ADMIN` is only for deleting an `mwg-…` interface of kind `wireguard`.
The group lets root give the `.netdev` file to `systemd-network` without
`CAP_CHOWN`. A test unit with only `SupplementaryGroups`, `CapabilityBoundingSet`,
`NoNewPrivileges`, `ProtectSystem`, `ReadWritePaths` and `UMask` from this list
wrote a file with the right group and mode, reloaded networkd, and could not
write elsewhere in `/etc` (tried).

## Tests and the other root folder

-   The package is a library and a small program. The library takes the folder,
    the expected owner, the bus, polkit, networkd and the "delete interface" step
    from its caller. Unit tests pass a temporary folder and fakes.
-   The installed program passes fixed values: `/etc/systemd/network`, user 0 and
    the system bus. It reads **no** argument, environment variable or settings
    file, and it exits with an error if it is given an argument.
-   To run the helper on a private bus, a separate Cargo example,
    `examples/dev-helper.rs`, takes `--root` and `--bus`. It refuses to run as
    user 0 and refuses a root of `/`. `cargo build --release` does not build
    examples, and the package installs programs by name.
-   Tests check that the installed program refuses arguments and ignores
    environment variables that look like an override, and that
    `contrib/aur/PKGBUILD` does not name the example.

## Threat model

**What is protected:** root's rights, other files, WireGuard keys, and where the
computer's traffic goes. **Trusted:** root, the kernel, systemd, polkit, the bus,
and an administrator who types a password. **Not trusted:** every caller,
including `ivaldi` and its plugins, and every value they send.

**Who can call it.** Any local process can send a message. Only one that polkit
places in an active local session gets further. A process of another user, a
remote login and a switched-away session are refused. Nothing listens on the
network.

| A hostile caller tries | Defence |
|---|---|
| to change settings without permission | polkit check before each change; no answer from polkit is a no |
| to swap its process for a trusted one during the check | the subject is the unique bus name, which the bus sets and never reuses |
| to change arguments after the prompt | the checked copy is what is used |
| to add a line, section or key, such as a second `[Match]` | typed values, narrow character sets, and the parser that reads the result back |
| to reach another file through `..`, `/` or an odd name | names are built by the helper, and file steps are relative to an open folder |
| to plant a symbolic or hard link, or a pipe, for the helper to follow | only root can write in the folder; also the checks on type, owner and links, `O_NOFOLLOW`, and writing by rename |
| to replace or delete the administrator's files | the mark and digest, `RENAME_NOREPLACE`, `ManagedElsewhere` |
| to take over an existing WireGuard interface | the `mwg-` prefix, and the refusal if the interface exists |
| to read a key through the helper, an error or a log | keys are never returned, logged or put in an error; file mode `0640` |
| to make networkd read another file or a credential | no path argument; a key cannot start with `@` |
| to learn about VPNs from another account | `read` is for active local users only; others are refused |
| to block the service or flood the user with prompts | limits on size, counts and waiting calls; a prompt only when the call allows it |
| to point the service at another folder | the installed program has no such option |

### What risk is left

1.  **The helper is root.** A flaw that runs a caller's code would be serious:
    user 0 can ask other system services for things over the bus, whatever its
    own sandbox says. Safe Rust, six methods and few dependencies make this less
    likely. *Alternative:* its own system user. It would need `CAP_DAC_OVERRIDE`
    and `CAP_CHOWN` to write root's files, and a polkit rule for networkd, but it
    would not be root to the rest of the system.
2.  **A program that already runs as the user** can wait for the page to be
    authorized and then act through that process, if the system lets it take over
    processes of the same user. It can also open a prompt of its own at a moment
    when the user expects one. `auth_admin` in place of `auth_admin_keep` closes
    the first case only for later calls, and costs a password for each change.
3.  **An authorized change can send traffic elsewhere**: a hostile gateway, DNS
    server or VPN. This is what the setting is for, so an imported VPN file needs
    a clear summary on the page before it is saved.
4.  **Key copies** stay in backups, snapshots and freed disk blocks. The key is
    not encrypted on disk, so disk encryption is the protection against theft.
5.  **A hotspot makes the computer a router.** networkd switches IPv4 forwarding
    on for every interface. It stayed on after the file was removed, and after
    networkd restarted (tried). The helper changes no firewall rule, so a
    firewall may also block the hotspot.
6.  **A reload takes up everything in the folder**, including files that an
    administrator changed and has not applied yet.
7.  **Root acting at the same moment**, for example saving a file between the
    helper's check and its rename, can still lose an edit.
8.  **A VPN for all IPv4 traffic leaves IPv6 outside**, unless its allowed IPs
    cover IPv6 too. The page should say so.

## Not checked

-   A complete WireGuard connection. Only the first handshake packet and the
    routes were seen; the other side was a plain socket.
-   A Wi-Fi client that joins the hotspot, gets an address and reaches the
    internet. Real Wi-Fi hardware was not used.
-   iwd with `EnableNetworkConfiguration=true` while the hotspot file exists. iwd
    then also has address and DHCP settings for an access point (source, `ap.c`).
    The interface got one address in the trial, but which DHCP server would
    answer a client was not seen. The hotspot task must settle this.
-   The full service unit above. Only the settings named there were tried.
-   The polkit actions. They come from its manual, source and networkd's policy
    file; no prompt was run.
-   `UseDNS=no` together with an own DNS list, prefixes from 1 to 7 for a VPN that
    takes all traffic, and versions other than those listed in
    [Sources](#sources).
