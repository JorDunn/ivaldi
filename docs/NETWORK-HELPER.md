# The network helper

Design and threat model of the small system service that saves network settings
for `ivaldi`. The service runs as root, so the maintainer approved this design
before it was built (#18). The code is in `network-helper/`, and the files that
install it are in `contrib/network-helper/`.

The user's pages (Wi-Fi, wired and IP, WireGuard, hotspot) run without extra
rights. They read state from systemd-networkd and iwd themselves. They call the
helper only to list, save or remove Midgard's own files in
`/etc/systemd/network`.

## Approved choices

| # | Choice | Main alternative |
|---|---|---|
| 1 | Six narrow methods with typed arguments. No method takes a path, a file name, file text or a networkd key. | One general "write this file" method: smaller, but an authorized caller could then write anything networkd accepts. |
| 2 | One polkit action for each area. An active local user needs an administrator's password, kept for about five minutes. Inactive and remote sessions are refused, with [one exception](#who-may-call-what): a user who also has an active desktop session. | `auth_admin` (ask every time), or `auth_admin` for remote users in place of a refusal. |
| 3 | WireGuard keys are inside the `.netdev` file, mode `0640`, group `systemd-network`. | Separate key files, or encrypted credentials; see [Keys](#wireguard-keys). |
| 4 | WireGuard VPNs can be added and removed, not edited or switched off. To change one, remove it and add it again. | An edit method, which must handle "keep the old key". |
| 5 | The helper refuses to touch an interface that another file in `/etc` or `/run` already configures, or a Midgard file that someone edited by hand. Exception: while a Wi-Fi device is an access point, the hotspot's file wins over a user's general Wi-Fi file, **and over an administrator's own access point file**. Both stay as they are, and apply again when the hotspot stops. | Overwrite after a warning. For the hotspot: refuse, which blocks it for anyone with a Wi-Fi file of their own. |
| 6 | The service runs as root, with one capability (`CAP_NET_ADMIN`). | A system user of its own; see [What is left](#what-risk-is-left), item 1. |
| 7 | After a hotspot has run, IPv4 forwarding stays on until the computer restarts, and the page says so. #38 has an exception for this. | Three other ways; see [the options](#ipv4-forwarding-after-a-hotspot). |

## Sources

-   **Man**: the manual pages installed with systemd 262.2-1, polkit 128-2 and
    iwd 3.12-2 on Arch Linux.
-   **Source**: the upstream source at the tags systemd `v262.2`, polkit `128`
    and iwd `3.12`.
-   **Tried**: seen on 2026-12-26 in a throwaway virtual machine with those same
    packages, Linux 7.3.9, and simulated wired and Wi-Fi devices. The host's
    network, `/etc` and polkit rules were not touched. On 2026-12-27 the finished
    helper ran in another one (Linux 7.3.8), with the service unit, bus files and
    polkit policy of this repo.

What was not checked is listed [at the end](#not-checked).

## The D-Bus interface

System bus. The bus name and interface are `io.nodetwo.Midgard.Network1`, and
the object is `/io/nodetwo/Midgard/Network1`, as libmidgard's `docs/NAMING.md`
asks. The bus starts the helper when it is called (through
`midgard-network.service`), and the helper exits after 60 idle seconds. After an
`AddWireGuard` call that polkit allowed, it exits at once; see
[Keys](#wireguard-keys). It does not run at boot.

| Method | Arguments in | Returns | Polkit action |
|---|---|---|---|
| `List` | none | `a(s(sass)(sass)ass)` wired, `a(ssasasa(ssasqb)s)` WireGuard, `s` hotspot interface or empty | `read` |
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
-   **Wired entry out**: interface, IPv4, IPv6, DNS servers, state.
-   **WireGuard entry out**: name, interface, addresses, DNS servers, peers,
    state. A peer out is `(ssasqb)`: public key, endpoint, allowed
    IPs, keepalive, and whether a preshared key is set. **No key that is secret
    is ever returned.**

The state is `ok`, `edited` (changed by hand) or, for a VPN, `incomplete` (a
[crash](#taking-up-and-undoing-a-change) left only part of it). An entry that is
not `ok` comes back with its name and empty values. The hotspot has no state: a
hotspot file that was changed by hand shows as no hotspot, and `SetHotspot` answers
`EditedByHand`.

### Errors

Names start with `io.nodetwo.Midgard.Network1.Error.`, except the first two. An
error text names the argument that is wrong. It never repeats a value.

| Error | Meaning | Methods |
|---|---|---|
| `org.freedesktop.DBus.Error.AccessDenied` | polkit refused, or the user closed the prompt | all |
| `org.freedesktop.DBus.Error.InteractiveAuthorizationRequired` | a password is needed, and the call did not allow a prompt | all |
| `InvalidValue` | an argument breaks a rule in [Checking values](#checking-values) | all but `List` |
| `NoSuchInterface`, `WrongInterfaceType` | the interface is missing, or is not wired (or not Wi-Fi, for the hotspot) | `SetWired`, `SetHotspot` |
| `ManagedElsewhere` | another file configures this interface. For the hotspot, also: the interface is not in access point mode | `SetWired`, `AddWireGuard`, `SetHotspot` |
| `UnsafeFolder` | `/etc/systemd/network` is missing, is a link or behind one, is not root's, or can be written by others than root; nothing was changed | all |
| `NotOurs` | a file with the right name lacks Midgard's mark, is not a plain file, or cannot be read | all but `List` |
| `EditedByHand` | a Midgard file was changed after the helper wrote it | all but `List` |
| `AlreadyExists`, `NotFound` | the VPN or its interface exists already; there is nothing to remove | `AddWireGuard`; `Remove…` and `SetHotspot("")` |
| `Conflict` | a second VPN that takes all traffic | `AddWireGuard` |
| `Busy` | too many calls are waiting, or the helper is stopping | all |
| `NetworkdUnavailable` | systemd-networkd is not running; nothing was written | all but `List` |
| `WriteFailed` | the file could not be written; nothing changed | all but `List` |
| `ApplyFailed` | networkd did not take the change; it was undone | all but `List` and `RemoveWireGuard` |
| `UndoFailed` | as above, and the undo failed too; the text names the files | all but `List` and `RemoveWireGuard` |
| `NotFinished` | the VPN is only partly removed; call again. It stays so if an interface with the VPN's name is not Midgard's, because the helper does not delete that. | `RemoveWireGuard` |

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
    graphical session (source, `polkitbackendsessionmonitor-systemd.c`). So a
    user who is logged in over SSH, **and** has an active desktop session on the
    computer, can use `systemd-run --user` to count as active and local. `read`
    then passed with no password, and `set-wired` asked for one. Without a
    desktop session, or from the SSH session itself, both were refused (tried).
-   **"Active" is about the user, not the one session.** For polkit 128, a session
    counts as active while *any* session of its user is active, and an SSH session
    always is (source, the same file). So a user who switched away from the desktop
    is refused, but not while the same user is also logged in over SSH (both
    tried).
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

Calls that may wait at the same time: one for each connection, four for each user,
and 16 in all. The bus tells the helper which user a connection belongs to. One
user's programs can thus fill their own four places, but not everyone's.

**For page authors:** `List` counts too. While a call of a page waits for a
password, a second call on the same bus connection gets `Busy` at once, also a
`List`. So call `List` before the change or after its answer, or use a second
connection. Do not show this `Busy` as an error of the first call.

The D-Bus policy file lets only root own the name. It lets any local user send
to the interface, because polkit makes the decision.

## The files

All are in `/etc/systemd/network`. The helper writes nowhere else.

| File | Holds | Owner | Mode | Polkit action | Name rule |
|---|---|---|---|---|---|
| `50-midgard-wired-<interface>.network` | addresses, gateway, DNS | `root:root` | `0644` | `set-wired` | interface rule below |
| `50-midgard-wg-<name>.netdev` | WireGuard keys and peers | `root:systemd-network` | `0640` | `set-wireguard` | VPN name rule below |
| `50-midgard-wg-<name>.network` | VPN addresses, DNS, routing rules | `root:root` | `0644` | `set-wireguard` | VPN name rule below |
| `05-midgard-hotspot.network` | addresses and sharing | `root:root` | `0644` | `set-hotspot` | fixed |
| `.midgard-new-<16 hex digits>` | a `.network` file being written, for a moment; never a key | `root:root`, then as its target | `0600`, then as its target | that of its target | random, made by the helper |

-   networkd must be able to read the `.netdev` file as user `systemd-network`.
    With `0600 root:root` it reported "Permission denied", yet the reload
    succeeded (tried).
-   `50` is below `70`, the limit that man `systemd.network(5)` advises, so these
    files win over the defaults in `/usr/lib`.
-   The first matching file in name order wins (same page). So a user's `10-…`
    file beats a `50-midgard-…` file, which would itself beat a user's `60-…`
    file. For wired and VPN interfaces, `ManagedElsewhere` covers both cases.
-   **The hotspot's file starts with `05`**, so that it wins over a user's own
    Wi-Fi file, such as `25-wireless.network`. With `50`, that file won in access
    point mode too, and the hotspot got no address. With `05`, the hotspot's file
    won in access point mode, and the user's file applied again in station mode,
    even with the hotspot's file still there (tried). A file that sorts before
    `05` still wins, and gives `ManagedElsewhere`. An administrator's own file
    for access point mode is set aside while the hotspot's file exists.
-   The helper finds the number of the group `systemd-network` in `/etc/group`.
    Without that group, `AddWireGuard` answers `WriteFailed` and writes nothing.

The first line of each file is Midgard's mark:

```ini
# midgard-network 1 sha256=<digest of everything after this line>
```

### Never touching another file

The mark finds mistakes and hand edits. It is not a defence against root, who
can write any mark. The defences are:

1.  **No path comes from a caller.** The folder is fixed. The file name is built
    from a checked name that cannot hold `/`, and `.` and `..` are refused.
2.  **The folder is opened once for each call, safely**: with `openat2` and
    `RESOLVE_NO_SYMLINKS`. It must be a real folder, owned by root, and not
    writable by group or others. If not, the call answers `UnsafeFolder`. All
    later steps of the call are relative to that open folder.
3.  **An existing target is checked before it is changed or removed.** It is
    opened with `O_NOFOLLOW` and `O_NONBLOCK`. It must be a plain file, owned by
    root, with one hard link, at most 64 KiB, and with a mark whose digest
    matches. If not, the answer is `NotOurs` or `EditedByHand`.
4.  **Writing never opens the target.** A `.netdev` file, which holds keys, is
    written as a file with no name (`O_TMPFILE`, `0600`), gets its group and
    mode, and is synced. A hard link then gives it its name, and fails if that
    name exists (tried). Other files hold no secret. They go to a temporary file
    (`O_CREAT|O_EXCL|O_NOFOLLOW`, `0600`) and are renamed into place, with
    `RENAME_NOREPLACE` when no file should be there yet. A link, a rename or an
    unlink never follows a symbolic link at the target.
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
| Interface | 1 to 15 of `A-Z a-z 0-9 . _ -`; starts with a letter or digit; not all digits; not `all` or `default`. It must exist, and be the interface's own name: equal to `Name` in networkd's description, not one of its alternative names. networkd's `Name=` matches those too (man; tried), so one card could otherwise get two files. For wired, networkd's type is `ether` with no kind, so bridges and virtual devices are refused. For the hotspot, the type is `wlan`. |
| VPN name | 1 to 11 of `a-z 0-9 -`; starts with a letter or digit. The interface is `mwg-<name>`, at most 15 characters. |
| Mode | exactly `auto`, `manual` or `off`; not `off` for both families |
| Address | an IP address and prefix length of the right family; not multicast, broadcast, loopback or unspecified (networkd reads `0.0.0.0/24` as "pick one"); prefix not 0; at most 8 for each family. A VPN needs at least one. |
| Any IP address | not an IPv4 address inside an IPv6 one (`::ffff:…`), which would get round the rules for IPv4 |
| Gateway | an IP address, by the same rule as an address, inside the subnet of one of the addresses, or an IPv6 link-local address |
| DNS server | an IP address only: no port, interface or server name; not multicast, broadcast or unspecified; at most 8 |
| Private, preshared and public key | exactly 44 characters of Base64 that decode to 32 bytes and encode back to the same text; not all zero. So a key cannot start with `@`, which networkd reads as a credential name. |
| Listen port | 0 (automatic) to 65535 |
| Endpoint | an IPv4 address, an IPv6 address in brackets, or a host name of at most 253 characters (labels of 1 to 63 `A-Z a-z 0-9 -`, with no `-` at either end; the last label is not all digits, as in a mistyped address), then `:` and a port from 1 to 65535. An address is not multicast, broadcast or unspecified. |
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
    `systemd.netdev(5)` advises for a key in the file. The key and the VPN's
    settings are thus one file, which appears and goes away in one step. While it
    is written it has no name, so a crash leaves no temporary file with a key.
-   **Never read back.** No method returns one. An ordinary user can read it from
    neither the file nor `networkctl cat`, and it is not in networkd's
    `DescribeLink` (tried).
-   **Never logged.** In the helper, keys have a type that prints as `[hidden]`.
    Message bodies are not logged, errors do
    not hold values, and core dumps are off. networkd's journal did not show the
    keys (tried), and its key parser does not print the value (source,
    `wireguard.c`).
-   **In memory**, the helper clears the decoded keys and the finished file text
    after use. `List`, the digest check and the search for a second VPN that takes
    all traffic read `.netdev` files, and that text is cleared too. No old text with
    a key is kept, because VPN files are never replaced or restored. The D-Bus
    message is not cleared: it passes through buffers of the bus, the kernel and the
    D-Bus library that the helper does not control. Neither is the working memory of
    the digest, up to 64 bytes. So the helper exits as soon as `AddWireGuard` has
    replied and no other call waits, and it never writes a core dump. Swap can still
    hold a copy.
-   **The early exit is only for a call that polkit allowed**, whether the change
    then worked or not. If refused and invalid calls counted too, any local user
    could make the helper stop and start over and over. The key of such a call stays
    in memory until the idle exit, at least 60 seconds later.
-   **Removed** by `RemoveWireGuard`, which deletes the key's file first and then the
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

While a reload runs, networkd refuses another one with `AlreadyReloading`. The
helper then tries again every 100 milliseconds, within the time that the step has.
There is no one limit for a whole change; see
[How long a change can take](#how-long-a-change-can-take).

**A good reply from `Reload` proves little.** networkd replies with success for a
broken file and for a file it cannot read (tried). So the helper looks at the
result, through `DescribeLink`:

| Method | Before the change | The change worked when, within 10 seconds |
|---|---|---|
| `SetWired` | the interface's `NetworkFile` is empty, in `/usr`, or Midgard's file **for this name**; if not, `ManagedElsewhere` | `NetworkFile` is Midgard's and the state is `configured`, or `configuring` when a mode is `auto` or there is no cable |
| `AddWireGuard` | no `.netdev` file with this name and no interface `mwg-<name>` exist | the interface exists, `NetDevFile` and `NetworkFile` are Midgard's, and the state is `configured` |
| `SetHotspot(interface)` | the interface is Wi-Fi. The page has already set access point mode. | `NetworkFile` is Midgard's. networkd picks the file as soon as the mode is set, before the access point starts (tried). |
| `RemoveWired`, `SetHotspot("")` | the file is Midgard's, or absent | `Reload` succeeds and `NetworkFile` is not Midgard's |
| `RemoveWireGuard` | each file is Midgard's, or absent; at least one exists | `Reload` succeeds and the interface is gone |

If another file still wins after `SetWired`, `AddWireGuard` or `SetHotspot`, the
change is undone and the error is `ManagedElsewhere`. The helper waits the full 10
seconds first, because networkd may still be at work.

**Undo.** For `SetWired`, `RemoveWired` and `SetHotspot`, the helper keeps the old
text in memory. On failure it puts the old file back, or removes the new one, and
reloads again. If someone else changed the file in the meantime, it stays, and the
error is `UndoFailed`. A failed `AddWireGuard` is undone with the steps of
`RemoveWireGuard`. The caller gets `ApplyFailed` or, if the undo did not work,
`UndoFailed`. **`RemoveWireGuard` is never undone**, because that would write the
key to disk again. If it cannot finish, it answers `NotFinished`, and the user
calls it again.

**A crash between two steps** leaves whole files, because each arrives in one
step. The order of the steps makes sure that a further call can always finish or
clear the work:

| Method | Steps, in order | After a crash between them |
|---|---|---|
| `SetWired`, `SetHotspot(interface)` | 1 put the file in place; 2 reload; 3 check | After 1: `List` shows the new values, networkd still uses the old ones, and any later reload applies them. After 2: the change is active but was not checked. In both cases the page shows the real state, and `Set…` or `Remove…` works. |
| `RemoveWired`, `SetHotspot("")` | 1 delete the file; 2 reload; 3 check | After 1: networkd still uses the deleted settings. So these calls reload **even if there is no file**, and only then answer `NotFound`. |
| `AddWireGuard` | 1 write `.network`; 2 write `.netdev`; 3 reload; 4 check | After 1: `List` shows the VPN as `incomplete`; there is no key and no interface. After 2 or 3: `List` shows it as `ok`, active or not. `RemoveWireGuard` clears each case. |
| `RemoveWireGuard` | 1 delete `.netdev`; 2 reload; 3 delete the interface; 4 delete `.network`; 5 reload | After 1 to 3: the `.network` file is still there, so `List` shows the VPN as `incomplete`, and a new call does all steps again. After 4: only a definition that matches nothing is left in networkd's memory, until the next reload. |

-   Step 3 of `RemoveWireGuard` deletes `mwg-<name>` only if its kind is
    `wireguard` and networkd names no other `.netdev` file for it. After steps 1
    and 2, the interface was still up with the `.network` file in place. After it
    was deleted, a reload did not bring it back (tried).
-   `AddWireGuard` replaces a leftover `.network` file, but only if the interface
    does not exist. If it does, the answer is `AlreadyExists`, and the user
    removes the `incomplete` entry first.
-   A crash during an undo leaves one of the states above.
-   When systemd stops the service, a change that runs is finished or undone first
    (tried), and its caller gets the answer. A call that waits for a password gets
    `Busy` at once, and a call that waits for the lock gets it when that change
    ends. A password prompt can stay on the screen until then; a password typed
    into it changes nothing, although polkit may keep the authorization. Then the helper waits at most 5 seconds for the answers
    to go out, and exits. The longest change and this wait fit in the 90 seconds
    that systemd gives a service to stop by default, which the unit does not change.
-   The same happens when the request to stop comes after the helper gave up its
    name because it was idle, which is when systemd usually sends it.

### How long a change can take

Each step that waits for networkd has a limit of its own: 10 seconds, and 5 for
the kernel to delete an interface. An undo is never cut short to meet a limit for
the whole change. So the longest time is the sum of the steps, when each step ends
just inside its limit:

| Method | Longest time | Made of |
|---|---|---|
| `SetWired`, `SetHotspot(interface)` | 30 s | find the interface, change, undo |
| `RemoveWired`, `SetHotspot("")` | 20 s | change, undo |
| `AddWireGuard` | 65 s | look for the interface, change, undo with the 45 s of `RemoveWireGuard` |
| `RemoveWireGuard` | 45 s | reload, find the interface, delete it, wait until it is gone, reload |

The times start when the helper starts on the change. Before that, a call can
wait for the password prompt, which has no limit, and for the changes of the
calls before it. A page chooses its own limit from these numbers. When that limit
passes, the page does not know the result: the helper goes on, so the page reads
the real state again.

**The helper cannot know that a valid setting is a wrong one**, such as a gateway
that does not answer. The page shows the real state, and the user changes it or
goes back with `RemoveWired`.

## From the pages to the methods

| Page | The user wants | Calls |
|---|---|---|
| Wired and IP | see state, addresses, gateway, DNS | networkd's `DescribeLink` for the real state; `List` for what Midgard saved |
| | automatic, fixed or no addresses | `SetWired`; the table below gives the settings |
| | own DNS servers | `SetWired`, DNS list: `DNS=`, and `UseDNS=no` for DHCP and router advertisements, so that only these servers are used |
| | the system's default again | `RemoveWired` |
| WireGuard | list | `List`, and `DescribeLink` for state |
| | add by hand or import | `AddWireGuard`. The page reads the imported file. It reports what has no argument here (`PostUp`, `Table`, `MTU` and so on) and never runs it. |
| | remove | `RemoveWireGuard` |
| Hotspot | start | on iwd: set the device's mode to `ap`; then `SetHotspot(interface)`; then on iwd: `AccessPoint.Start(name, passphrase)` |
| | stop, or a start that failed | on iwd: `AccessPoint.Stop`, then `SetHotspot("")`, then the old mode |
| Wi-Fi | join, forget | none: iwd does this |

**What each mode writes.** `DHCP=` is one setting for both families: `yes`,
`ipv4`, `ipv6` or `no`, for the families in mode `auto`.

| Mode | IPv4 | IPv6 |
|---|---|---|
| `auto` | in `DHCP=` | in `DHCP=`; `IPv6AcceptRA=yes` |
| `manual` | not in `DHCP=`; `Address=`, `Gateway=` | not in `DHCP=`; `IPv6AcceptRA=no`; `Address=`, `Gateway=` |
| `off` | not in `DHCP=`; no address | not in `DHCP=`; `IPv6AcceptRA=no`; `LinkLocalAddressing=no`, so there is no link-local address either (tried) |

**Stopping a hotspot can ask for a password**, because `SetHotspot("")` needs
`set-hotspot` and the kept password may be older than five minutes. If the user
declines, the access point is off but `05-midgard-hotspot.network` stays. That is
harmless in station mode, where the file does not match. But it still sets aside an
administrator's own access point file, and it applies again as soon as the interface
is in access point mode. So the page puts the old mode back in any case, still shows
the file that `List` reports, and offers to remove it again.

The hotspot's name and passphrase go to iwd only. The helper never sees them.

**Hotspot file.** It matches the interface name and `WLANInterfaceType=ap`. It
sets `Address=0.0.0.0/24` (networkd picks a free private subnet), `DHCPServer=yes`
and `IPMasquerade=ipv4`. With iwd's `Start`, networkd applied it and gave the
interface an address (tried). It is IPv4 only, because IPv6 sharing changes how
other interfaces accept router advertisements (man `systemd.network(5)`).

### IPv4 forwarding after a hotspot

`IPMasquerade=` makes networkd switch IPv4 forwarding on for the whole computer,
and nothing switches it off again. While it is on, other computers on the same
network can send traffic through this one. The maintainer chose option A in #18:

| Option | Cost |
|---|---|
| **A. Leave it on, and say so on the page. Chosen.** | #38 has an exception for forwarding. The computer forwards until it restarts. |
| B. The helper notes the old value, and restores it when the hotspot stops | It breaks containers or virtual machines that started in the meantime and need forwarding. networkd also remembers its own "on": after forwarding was switched off by hand, the next interface that networkd configured had it on again (tried). The helper would need to write kernel settings and keep the old value across its own restarts. |
| C. As B, and restart networkd | It interrupts every connection that networkd manages, and still breaks containers and virtual machines. |
| D. The administrator sets `IPv4Forwarding=` in `networkd.conf` | Nothing changes behind the user's back, but the hotspot does not share the connection until someone has done this by hand. |

The other options can break something the user did not touch, or do not work without
an administrator.

### Routing for a VPN

**VPN that takes all traffic.** This is a VPN with an allowed IPv4 range wider
than `/8`, or an allowed IPv6 range wider than `/7`. So `fc00::/7`, the whole
private IPv6 range, does not count. For such a VPN the helper adds a
`FirewallMark=` and a `RouteTable=` of its own (both 19799), two
`[RoutingPolicyRule]` sections (priorities 32764 and 32765) for each family with an
allowed range, and `Domains=~.` if DNS servers are given. Other traffic then goes
into the tunnel, and the tunnel's own packets do not (tried for `0.0.0.0/0` and
`::/0`). A family with only narrow ranges needs the rules too, because `RouteTable=`
moves the routes of both families (tried for `0.0.0.0/0` with `fd08::/64`). Only one
such VPN can exist. For other VPNs, `RouteTable=main` adds plain routes.

### Not covered

-   IP settings for Wi-Fi. A joined network gets an address only if iwd's
    `EnableNetworkConfiguration` is on, or if a `.network` file for Wi-Fi exists.
    The system's administrator or package decides that today.
-   Wi-Fi networks that need a file in `/var/lib/iwd`, such as 802.1X.
-   Switching a VPN off without removing it.

## The service

`midgard-network.service` starts `/usr/lib/ivaldi/ivaldi-network-helper`, with:

```ini
[Unit]
StartLimitIntervalSec=0

[Service]
Type=dbus
BusName=io.nodetwo.Midgard.Network1
SupplementaryGroups=systemd-network
CapabilityBoundingSet=CAP_NET_ADMIN
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths=-/etc/systemd/network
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
`CAP_CHOWN`. With the whole unit, each method worked with networkd (tried).

**No start limit.** By default systemd refuses a unit that starts more than five
times in ten seconds, to everyone. The helper starts again after each
`AddWireGuard`, so a user who adds several VPNs in a row would meet that limit
(eight in a row worked without it, tried). Only an allowed call or an idle minute
ends the helper, so without a limit nobody can make it start in a loop.

**The dash in `ReadWritePaths=`** lets the service start without the folder. The
caller then gets `UnsafeFolder` (tried), and not a failed start. If the folder is
made while the helper runs, it is read-only for that helper, and a change answers
`WriteFailed` until the helper has exited.

## Tests and the other root folder

-   The package is a library and a small program. The library takes the folder,
    the expected owner, the bus, polkit, networkd and the "delete interface" step
    from its caller. Unit tests pass a temporary folder and fakes.
-   The installed program passes fixed values: `/etc/systemd/network`, user 0 and
    the system bus at `/run/dbus/system_bus_socket`. It reads **no** argument,
    environment variable or settings file, and it exits with an error if it is given
    an argument or does not run as root. It gives the address of the bus itself,
    because the D-Bus library would ask an environment variable for it.
-   To run the helper on a private bus, a separate Cargo example,
    `network-helper/examples/dev-helper`, takes `--root` and `--bus`. It brings
    stand-ins for networkd and polkit, so a page can be tried without either. The
    stand-in for polkit allows everything. The example refuses to run as user 0, a
    root of `/` and the system bus. `cargo build --release` does not build examples,
    and the package installs programs by name.
-   Tests check that the installed program refuses arguments, that its source reads
    no environment variable, and that `contrib/aur/PKGBUILD` does not name the
    example. The program is not started to show the second, because it would use the
    real system bus.
-   `network-helper/tests/private_bus.rs` starts a `dbus-daemon` of its own.

```bash
mkdir -p /path/to/scratch
dbus-run-session -- sh -c 'cargo run -p ivaldi-network-helper --example dev-helper -- \
  --root /path/to/scratch --bus "$DBUS_SESSION_BUS_ADDRESS"'
```

## Threat model

**What is protected:** root's rights, other files, WireGuard keys, and where the
computer's traffic goes. **Trusted:** root, the kernel, systemd, polkit, the bus,
and an administrator who types a password. **Not trusted:** every caller,
including `ivaldi` and its plugins, and every value they send.

**Who can call it.** Any local process can send a message. Only one that polkit
places in an active local session gets further. A user with no active desktop
session is refused, and so is a process inside a remote or switched-away session.
A remote login of the user who *has* the active desktop session can get round
this; see [What is left](#what-risk-is-left), item 3. Nothing listens on the
network.

| A hostile caller tries | Defence |
|---|---|
| to change settings without permission | polkit check before each change; no answer from polkit is a no |
| to swap its process for a trusted one during the check | the subject is the unique bus name, which the bus sets and never reuses |
| to change arguments after the prompt | the checked copy is what is used |
| to add a line, section or key, such as a second `[Match]` | typed values, narrow character sets, and the parser that reads the result back |
| to reach another file through `..`, `/` or an odd name | names are built by the helper, and file steps are relative to an open folder |
| to plant a symbolic or hard link, or a pipe, for the helper to follow | only root can write in the folder; also the checks on type, owner and links, `O_NOFOLLOW`, and writing by rename |
| to replace or delete the administrator's files | the mark and digest, a new file never replaces another, `ManagedElsewhere` |
| to take over an existing WireGuard interface | the `mwg-` prefix, and the refusal if the interface exists |
| to read a key through the helper, an error or a log | keys are never returned, logged or put in an error; file mode `0640` |
| to make networkd read another file or a credential | no path argument; a key cannot start with `@` |
| to learn about VPNs from another account | `read` needs an active local session of the caller's own user |
| to block the service or flood the user with prompts | limits on size and counts, and on waiting calls for each connection and user; a prompt only when the call allows it; no early exit for a refused or invalid call, and no start limit |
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
3.  **A remote login can count as local.** If the user also has an active desktop
    session, a program started over SSH with `systemd-run --user` can read the
    saved settings with no password, even while the desktop session is switched
    away. It can also ask for a change, and the prompt
    then appears on the desktop, where the person at the computer may accept it.
    It cannot change anything without an administrator's password. The helper
    cannot tell the two apart by polkit's answer. Asking for a password for
    `read` too would close the first part, at the cost of a prompt each time a
    page opens.
4.  **An authorized change can send traffic elsewhere**: a hostile gateway, DNS
    server or VPN. This is what the setting is for, so an imported VPN file needs
    a clear summary on the page before it is saved.
5.  **Key copies** stay in backups, snapshots and freed disk blocks, and for a
    time in memory (see [Keys](#wireguard-keys)). The key is not encrypted on
    disk, so disk encryption is the protection against theft.
6.  **A hotspot makes the computer a router.** networkd switches IPv4 forwarding
    on for every interface. It stayed on after the file was removed, and after
    networkd restarted (tried); see
    [the options](#ipv4-forwarding-after-a-hotspot). The helper changes no
    firewall rule, so a firewall may also block the hotspot.
7.  **A reload takes up everything in the folder**, including files that an
    administrator changed and has not applied yet.
8.  **Root acting at the same moment**, for example saving a file between the
    helper's check and its rename, can still lose an edit.
9.  **A VPN for all IPv4 traffic leaves IPv6 outside**, unless its allowed IPs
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
-   A graphical polkit prompt. The password was typed into polkit's text agent on a
    console: the right one saved the file, and a wrong one was refused (tried).
-   How long polkit keeps a password, and for which processes.
-   A crash or a power cut in the middle of a change on a real system. Unit tests
    cover the states that a crash leaves.
-   `UseDNS=no` on a network that offers DNS servers, a VPN that takes all traffic
    with ranges other than `/0`, and versions other than those listed in
    [Sources](#sources).
