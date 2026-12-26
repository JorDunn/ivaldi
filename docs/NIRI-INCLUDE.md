# How niri merges an included file

Midgard will write its niri settings to an include file that it owns. This
document records what niri does with such a file. The conclusions are at the
[end](#conclusions).

-   niri version: `niri 26.04 (8ed0da4)`, Arch Linux.
-   Date: 2026-12-26.
-   Source read to explain the results: the niri `v26.04` tag
    (`niri-config/src/lib.rs`, `input.rs`, `layout.rs`, `src/input/mod.rs`,
    `src/niri.rs`, `src/utils/watcher.rs`) and its `Configuration: Include` wiki
    page.

## What "observed" means here

-   **Running**: seen in a running nested niri. All results are of this kind,
    except where the text says otherwise.
-   **Validate**: only `niri validate` accepted or rejected the file. It shows
    that the file parses, not what niri does with it.
-   **Source**: read in the source or the wiki, not tried.

Not tried in a running niri: `touchpad`, `mouse` and the other pointer sections
(a nested niri has no pointer devices of its own), and real monitors (the only
output is the nested window, named `winit`). Of window rules, only the one case
in experiment 11 was run.

## How to repeat the experiments

You need a running niri session, `bash`, `python3` and `xkbcli`. Make an empty
folder, save the two files below in it, then run:

```bash
# start
bash
source ./lib.sh
outer_up
```

Then paste the blocks of each experiment, in the order given. Each experiment
starts with `new`, so you can also run one alone. Finish with:

```bash
# finish
finish
```

The setup is two nested niri windows. The niri under test runs inside an outer
one. The outer one exists so that key presses can be sent to the inner one
without any input reaching your real session. Your session shows one new window.
Both use scratch files only, and neither is started with `--session`.

Every `main.kdl` starts with these two lines, which `main` adds:

```kdl
hotkey-overlay { skip-at-startup; }
xwayland-satellite { off; }
```

`inc.kdl` is the included file. `include "inc.kdl"` is relative to the folder
of the file that holds the line.

How each value is read:

| Command | What it shows |
| --- | --- |
| `repeat` | the keyboard repeat rate and delay that a new client gets |
| `window` | the size niri gives a new window |
| `output` | scale, transform, logical size and position of the output |
| `layouts` | the keyboard layouts; `*` marks the active one |
| `press CODE...` | holds the keys with these codes, then releases them |
| `loaded` | whether the last config load failed |

The nested window takes the size your real session gives it, so output and
window sizes differ between machines. The differences stay the same: here the
output is 1198 x 1393, and a window's height is the output height minus twice
`gaps`, minus `struts` and `border`.

### `wl.py`

```python
"""Small Wayland client for the niri include experiments (stdlib only).

Usage: wl.py PID DISPLAY repeat | window | key KEYMAP CODE...

PID is the nested niri that must own DISPLAY. The script stops if another
process owns it, so it cannot type into the real session by mistake.
"""

import array
import os
import socket
import struct
import sys
import time

pid, display, command, *args = sys.argv[1:]
sock = socket.socket(socket.AF_UNIX)
sock.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], display))
peer = struct.unpack("3i", sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
if peer != int(pid):
    sys.exit(f"{display} belongs to pid {peer}, not {pid}: refusing")
sock.settimeout(5)

last_id = 1
buffer = b""


def new_id():
    global last_id
    last_id += 1
    return last_id


def uint(*values):
    return struct.pack(f"={len(values)}I", *values)


def string(text):
    data = text.encode() + b"\0"
    return uint(len(data)) + data + b"\0" * (-len(data) % 4)


def send(obj, opcode, body=b"", fd=None):
    message = uint(obj, (8 + len(body)) << 16 | opcode) + body
    extra = [] if fd is None else [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))]
    sock.sendmsg([message], extra)


def event():
    global buffer
    while len(buffer) < 8 or len(buffer) < struct.unpack_from("=I", buffer, 4)[0] >> 16:
        data = sock.recv(65536)
        if not data:
            sys.exit("connection closed")
        buffer += data
    obj, word = struct.unpack_from("=II", buffer)
    body, buffer = buffer[8 : word >> 16], buffer[word >> 16 :]
    if obj == 1 and word & 0xFFFF == 0:
        sys.exit(f"protocol error: {body!r}")
    return obj, word & 0xFFFF, body


def roundtrip(handle=lambda *_: None):
    callback = new_id()
    send(1, 0, uint(callback))
    while True:
        obj, opcode, body = event()
        if obj == callback:
            return
        handle(obj, opcode, body)


registry = new_id()
send(1, 1, uint(registry))
names = {}


def on_global(obj, opcode, body):
    if obj == registry and opcode == 0:
        name, length = struct.unpack_from("=II", body)
        names[body[8 : 7 + length].decode()] = name


roundtrip(on_global)


def bind(interface, version):
    obj = new_id()
    send(registry, 0, uint(names[interface]) + string(interface) + uint(version, obj))
    return obj


if command == "repeat":
    seat = bind("wl_seat", 5)
    roundtrip()
    keyboard = new_id()
    send(seat, 1, uint(keyboard))

    def on_key(obj, opcode, body):
        if obj == keyboard and opcode == 5:
            rate, delay = struct.unpack("=ii", body)
            print(f"repeat-rate {rate} repeat-delay {delay}")

    roundtrip(on_key)

elif command == "window":
    compositor = bind("wl_compositor", 4)
    wm_base = bind("xdg_wm_base", 4)
    surface, xdg_surface, toplevel = new_id(), None, None
    send(compositor, 0, uint(surface))
    xdg_surface = new_id()
    send(wm_base, 2, uint(xdg_surface, surface))
    toplevel = new_id()
    send(xdg_surface, 1, uint(toplevel))
    send(surface, 6)
    size = None
    while True:
        obj, opcode, body = event()
        if obj == toplevel and opcode == 0:
            size = struct.unpack_from("=ii", body)
        elif obj == xdg_surface and opcode == 0 and size:
            print(f"window {size[0]} x {size[1]}")
            break

elif command == "key":
    keymap_path, *codes = args
    seat = bind("wl_seat", 5)
    manager = bind("zwp_virtual_keyboard_manager_v1", 1)
    keyboard = new_id()
    send(manager, 0, uint(seat, keyboard))
    with open(keymap_path, "rb") as file:
        text = file.read() + b"\0"
    fd = os.memfd_create("keymap")
    os.write(fd, text)
    send(keyboard, 0, uint(1, len(text)), fd)
    roundtrip()
    codes = [int(code) for code in codes]
    # All codes are held together, then released in reverse order.
    for state, order in ((1, codes), (0, codes[::-1])):
        for code in order:
            send(keyboard, 1, uint(int(time.monotonic() * 1000) & 0xFFFFFFFF, code, state))
            roundtrip()
            time.sleep(0.05)
    send(keyboard, 3)
    roundtrip()
```

### `lib.sh`

```bash
# Source from bash, in the folder that holds wl.py. Needs a running niri session.
KIT=$PWD
T=$(mktemp -d)
mkdir "$T/bin" "$T/home"
ln -s /usr/bin/true "$T/bin/waybar"
HOST_DISPLAY=$WAYLAND_DISPLAY
xkbcli compile-keymap --layout us >"$T/us.xkb"

# Start a nested niri: start NAME CONFIG PARENT_DISPLAY. Sets PID, DISP, SOCK.
# PATH holds only a stand-in: waybar, which the built-in default config starts
# when a config fails to load, is replaced by "true". Do not leave it out: see
# "A missing program at start" below.
start() {
  env -u NIRI_SOCKET -u NIRI_CONFIG -u DISPLAY HOME="$T/home" \
    XDG_CONFIG_HOME="$T/home/.config" DBUS_SESSION_BUS_ADDRESS="unix:path=$T/nobus" \
    PATH="$T/bin" WAYLAND_DISPLAY="$3" /usr/bin/niri -c "$2" >"$T/$1.log" 2>&1 &
  PID=$!
  DISP=
  for _ in $(seq 50); do
    DISP=$(grep 'listening on Wayland socket' "$T/$1.log" | grep -o 'wayland-[0-9]*' | head -1)
    SOCK=$XDG_RUNTIME_DIR/niri.$DISP.$PID.sock
    [ -n "$DISP" ] && [ -S "$SOCK" ] && break
    sleep 0.1
  done
  sleep 0.7
}

outer_up() {
  cat >"$T/outer.kdl" <<'KDL'
hotkey-overlay { skip-at-startup; }
xwayland-satellite { off; }
animations { off; }
window-rule { open-maximized true; }
KDL
  start outer "$T/outer.kdl" "$HOST_DISPLAY"
  OUTER_PID=$PID OUTER_DISP=$DISP
}

# The niri under test runs inside the outer one: up CONFIG
up() {
  down
  start inner "$1" "$OUTER_DISP"
  IN_PID=$PID IN_DISP=$DISP IN_SOCK=$SOCK
}
down() { [ -n "${IN_PID:-}" ] && kill "$IN_PID" && wait "$IN_PID" 2>/dev/null; IN_PID=; }
finish() { down; kill "$OUTER_PID"; wait "$OUTER_PID" 2>/dev/null; }

msg() { NIRI_SOCKET=${IN_SOCK:?} /usr/bin/niri msg "$@"; }
check() { /usr/bin/niri validate -c "$1" >"$T/validate.log" 2>&1; echo "validate exit $?"; }
repeat() { python3 -I "$KIT/wl.py" "$IN_PID" "$IN_DISP" repeat; }
window() { python3 -I "$KIT/wl.py" "$IN_PID" "$IN_DISP" window; }
# Key codes are sent to the OUTER niri, which passes them to the inner window.
# 63 = F5, 64 = F6, 56 = left Alt (the Mod key of a nested niri).
press() { python3 -I "$KIT/wl.py" "$OUTER_PID" "$OUTER_DISP" key "$T/us.xkb" "$@"; sleep 0.3; }
layouts() { msg keyboard-layouts | tail -n +2; }
output() { msg -j outputs | python3 -I -c 'import json,sys; o=json.load(sys.stdin)["winit"]["logical"]; print("scale", o["scale"], "transform", o["transform"], "size", o["width"], "x", o["height"], "position", o["x"], o["y"])'; }
# Result of the newest load: "failed": true or false.
loaded() { sleep 1.2; timeout 2 env NIRI_SOCKET="${IN_SOCK:?}" /usr/bin/niri msg -j event-stream | grep -o '"ConfigLoaded":{"failed":[a-z]*}'; }
# Start an experiment: new NAME. main and inc write its two files.
new() { down; D=$T/$1; mkdir -p "$D"; echo "== $1"; }
main() { { printf 'hotkey-overlay { skip-at-startup; }\nxwayland-satellite { off; }\n'; cat; } >"$D/main.kdl"; }
inc() { cat >"$D/inc.kdl"; }
probe() { repeat; window; }
```

## 1. `input`: different keys in the same section

Running.

```bash
new e1
inc <<'K'
input { keyboard { repeat-rate 40; }; }
K
main <<'K'
include "inc.kdl"
input { keyboard { repeat-delay 300; }; }
K
check $D/main.kdl; up $D/main.kdl; repeat
main <<'K'
input { keyboard { repeat-delay 300; }; }
include "inc.kdl"
K
up $D/main.kdl; repeat
```

Output:

```text
validate exit 0
repeat-rate 40 repeat-delay 300
repeat-rate 40 repeat-delay 300
```

**Result:** merged. `repeat-rate` from the include and `repeat-delay` from the
main file both apply, in either order.

`xkb` is the exception. It is one value, not a section that merges:

```bash
new e1x
inc <<'K'
input { keyboard { xkb { options "grp:alt_shift_toggle"; }; }; }
K
main <<'K'
input { keyboard { xkb { layout "de,fr"; }; }; }
include "inc.kdl"
K
up $D/main.kdl; layouts
main <<'K'
include "inc.kdl"
input { keyboard { xkb { layout "de,fr"; }; }; }
K
up $D/main.kdl; layouts
```

Output:

```text
 * 0 English (US)
 * 0 German
   1 French
```

**Result:** the later `xkb` block replaces the earlier one whole. In the first
run the include's `xkb` sets only `options`, and the German and French layouts
of the main file are gone: niri shows the system default. In the second run the
main file's block is later, so its layouts apply and the include's `options`
are lost (source; the options themselves are not shown by this command).

Pointer sections. Validate only:

```bash
new e1t
inc <<'K'
input { touchpad { natural-scroll; }; }
K
main <<'K'
input { touchpad { tap; }; }
include "inc.kdl"
K
check $D/main.kdl
```

Output:

```text
validate exit 0
```

**Result:** the two files are accepted. What applies was not observed. Source:
`touchpad`, `mouse`, `trackpoint`, `trackball`, `tablet` and `touch` are each
replaced whole by a later block, so `tap` from the main file would be lost.

## 2. `output`: different keys for the same output

Running. The include sets a position and the main file sets a scale.

```bash
new e2
inc <<'K'
output "winit" { position x=100 y=50; }
K
main <<'K'
output "winit" { scale 2; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; output
main <<'K'
include "inc.kdl"
output "winit" { scale 2; }
K
up $D/main.kdl; output
```

Output:

```text
validate exit 0
scale 2.0 transform Flipped180 size 599 x 696 position 0 0
scale 1.0 transform Flipped180 size 1198 x 1393 position 100 50
```

**Result:** not merged. The **first** `output` block for an output applies
whole, and the later one is ignored. With the include after the main block,
the include's position is ignored (scale 2, position 0 0). With the include
first, the main file's scale is ignored (scale 1, position 100 50). This is the
reverse of the other sections. `niri validate` accepts the files.

## 3. `layout`: different keys in the same section

Running.

```bash
new e3
inc <<'K'
layout { default-column-width { fixed 300; }; }
K
main <<'K'
layout { gaps 40; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; output; window
main <<'K'
include "inc.kdl"
layout { gaps 40; }
K
up $D/main.kdl; window
```

Output:

```text
validate exit 0
scale 1.0 transform Flipped180 size 1198 x 1393 position 0 0
window 300 x 1313
window 300 x 1313
```

**Result:** merged. Width 300 comes from the include and the height, output
height minus 80, from `gaps 40` in the main file. The order does not matter.

`struts` is replaced whole:

```bash
new e3s
inc <<'K'
layout { struts { bottom 50; }; }
K
main <<'K'
layout { struts { top 100; }; }
include "inc.kdl"
K
up $D/main.kdl; window
```

Output:

```text
window 575 x 1311
```

**Result:** the include's `struts` replaces the main file's. The height is the
output height minus 32 (default gaps 16) minus 50 (`bottom`). The `top 100` of
the main file is gone.

`border` needs `on` in an included file:

```bash
new e3b
inc <<'K'
layout { default-column-width { fixed 300; }; border { width 10; }; }
K
main <<'K'
include "inc.kdl"
K
up $D/main.kdl; window
inc <<'K'
layout { default-column-width { fixed 300; }; border { on; width 10; }; }
K
up $D/main.kdl; window
```

Output:

```text
window 300 x 1361
window 300 x 1341
```

**Result:** `border { width 10; }` in an included file does not turn the border
on. With `on`, the window loses 20 pixels of height (10 on each side; a `fixed`
width does not count the border). In the main file, `border {}` alone turns it
on (source).

Source: `focus-ring`, `border`, `shadow`, `tab-indicator` and `insert-hint`
merge property by property. `struts`, `preset-column-widths`,
`preset-window-heights` and `default-column-width` are replaced whole.

## 4. `binds`: different keys in the two files

Running. Key code 63 is F5 and 64 is F6.

```bash
new e4
inc <<'K'
binds { F6 { toggle-overview; }; }
K
main <<'K'
input { keyboard { xkb { layout "us,de,fr"; }; }; }
binds { F5 { switch-layout "next"; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; press 63; layouts; press 64; msg overview-state
```

Output:

```text
validate exit 0
   0 English (US)
 * 1 German
   2 French
Overview is open.
```

**Result:** merged. Both bindings work.

## 5. The same key in both files, before and after

Running, for `input` and `layout`. The include sets `repeat-delay 500` and
`gaps 10`; the main file sets `repeat-delay 300` and `gaps 40`.

```bash
new e5
inc <<'K'
input { keyboard { repeat-delay 500; }; }
layout { gaps 10; }
K
main <<'K'
include "inc.kdl"
input { keyboard { repeat-delay 300; }; }
layout { gaps 40; }
K
up $D/main.kdl; output; repeat; window
main <<'K'
input { keyboard { repeat-delay 300; }; }
layout { gaps 40; }
include "inc.kdl"
K
up $D/main.kdl; repeat; window
```

Output:

```text
scale 1.0 transform Flipped180 size 1198 x 1393 position 0 0
repeat-rate 25 repeat-delay 300
window 539 x 1313
repeat-rate 25 repeat-delay 500
window 584 x 1373
```

**Result:** the one written later wins.

| `include` line | `repeat-delay` | `gaps` (window height) | Winner |
| --- | --- | --- | --- |
| before the main settings | 300 | 40 (1313) | main file |
| after the main settings | 500 | 10 (1373) | include |

For `output` it is the other way round (experiments 2 and 7).

## 6. The same key binding in both files

Running. The layouts are `us,de,fr`: `next` selects German and `prev` selects
French, so the active layout shows which binding ran.

```bash
new e6
inc <<'K'
binds { F5 { switch-layout "prev"; }; }
K
main <<'K'
input { keyboard { xkb { layout "us,de,fr"; }; }; }
include "inc.kdl"
binds { F5 { switch-layout "next"; }; }
K
check $D/main.kdl; up $D/main.kdl; press 63; layouts
main <<'K'
input { keyboard { xkb { layout "us,de,fr"; }; }; }
binds { F5 { switch-layout "next"; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; press 63; layouts
```

Output:

```text
validate exit 0
   0 English (US)
 * 1 German
   2 French
validate exit 0
   0 English (US)
   1 German
 * 2 French
```

**Result:** no error. The later binding wins: the main file's when the include
is first, the include's when the include is last.

The same binding twice in **one** file is an error. Validate:

```bash
new e6d
main <<'K'
binds {
    F5 { switch-layout "next"; }
    F5 { switch-layout "prev"; }
}
K
check $D/main.kdl; grep -o 'duplicate keybind' $T/validate.log
```

Output:

```text
validate exit 1
duplicate keybind
```

niri compares bindings as written. `Mod+F5` and `Alt+F5` are two different
bindings, even where `Mod` is Alt, as in a nested niri. Key code 56 is left Alt:

```bash
new e6m
inc <<'K'
binds { Mod+F5 { switch-layout "prev"; }; }
K
main <<'K'
input { keyboard { xkb { layout "us,de,fr"; }; }; }
binds { Alt+F5 { switch-layout "next"; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; press 56 63; layouts
main <<'K'
input { keyboard { xkb { layout "us,de,fr"; }; }; }
include "inc.kdl"
binds { Alt+F5 { switch-layout "next"; }; }
K
up $D/main.kdl; press 56 63; layouts
```

Output:

```text
validate exit 0
   0 English (US)
 * 1 German
   2 French
   0 English (US)
   1 German
 * 2 French
```

**Result:** no error and no replacement. Both stay, and the one that comes
**first** wins: the main file's `Alt+F5` when it is before the include, the
include's `Mod+F5` when the include is before it. This is the reverse of the
case with equal spelling.

The same with `Mod` and `Super`, which are one key on most real sessions.
`mod-key-nested "Super"` makes the nested niri match. Key code 125 is left
Super:

```bash
new e6s
inc <<'K'
binds { Mod+F5 { switch-layout "prev"; }; }
K
main <<'K'
input { mod-key-nested "Super"; keyboard { xkb { layout "us,de,fr"; }; }; }
binds { Super+F5 { switch-layout "next"; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; press 125 63; layouts
main <<'K'
input { mod-key-nested "Super"; keyboard { xkb { layout "us,de,fr"; }; }; }
include "inc.kdl"
binds { Super+F5 { switch-layout "next"; }; }
K
up $D/main.kdl; press 125 63; layouts
```

Output:

```text
validate exit 0
   0 English (US)
 * 1 German
   2 French
   0 English (US)
   1 German
 * 2 French
```

**Result:** the same. The binding that comes first wins: the main file's
`Super+F5`, then the include's `Mod+F5`.

## 7. The same output in both files

Running. The include sets scale 1.5 and the main file sets scale 2. The last
two runs name the output by its other name, `"make model serial"`.

```bash
new e7
inc <<'K'
output "winit" { scale 1.5; }
K
main <<'K'
output "winit" { scale 2; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; output
main <<'K'
include "inc.kdl"
output "winit" { scale 2; }
K
up $D/main.kdl; output
inc <<'K'
output "Smithay Winit Unknown" { scale 1.5; }
K
up $D/main.kdl; output
main <<'K'
output "winit" { scale 2; }
include "inc.kdl"
K
up $D/main.kdl; output
```

Output:

```text
validate exit 0
scale 2.0 transform Flipped180 size 599 x 696 position 0 0
scale 1.5 transform Flipped180 size 798 x 928 position 0 0
scale 1.5 transform Flipped180 size 798 x 928 position 0 0
scale 2.0 transform Flipped180 size 599 x 696 position 0 0
```

**Result:** the first block in reading order applies, in all four runs:

| `include` line | Include names the output | Scale |
| --- | --- | --- |
| after the main block | `winit` | 2 |
| before the main block | `winit` | 1.5 |
| before the main block | `Smithay Winit Unknown` | 1.5 |
| after the main block | `Smithay Winit Unknown` | 2 |

So two blocks that name one monitor in two ways also count as the same output.

## 8. The included file is missing

Running. `loaded` prints `failed` for the newest load. A failed load shows
niri's config error notification and writes the reason to the log.

```bash
new e8
main <<'K'
input { keyboard { repeat-rate 40; }; }
include "inc.kdl"
K
check $D/main.kdl; grep -o 'failed to read included config[^:]*' $T/validate.log
up $D/main.kdl; loaded; output; probe
echo "-- file created"
echo 'layout { gaps 10; }' >$D/inc.kdl; loaded; probe
echo "-- file deleted"
rm $D/inc.kdl; loaded; probe
echo "-- main edited while the include is missing"
sed -i 's/repeat-rate 40/repeat-rate 50/' $D/main.kdl; loaded; probe
echo "-- file back"
echo 'layout { gaps 20; }' >$D/inc.kdl; loaded; probe
```

Output:

```text
validate exit 1
failed to read included config from "…
"ConfigLoaded":{"failed":true}
scale 1.0 transform Flipped180 size 1198 x 1393 position 0 0
repeat-rate 25 repeat-delay 600
window 575 x 1361
-- file created
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- file deleted
"ConfigLoaded":{"failed":true}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- main edited while the include is missing
"ConfigLoaded":{"failed":true}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- file back
"ConfigLoaded":{"failed":false}
repeat-rate 50 repeat-delay 600
window 569 x 1353
```

**Result:**

-   At start: `niri validate` fails. niri starts anyway, with its **built-in
    default config**. Nothing from the user's main file applies (repeat rate 25,
    not 40).
-   Creating the file fixes it with no restart: a missing include is watched.
-   Deleting it while niri runs: the reload fails and niri keeps the config it
    had. It keeps it until a load succeeds, so later edits to the **main** file
    do nothing (repeat rate stays 40 after it is set to 50).
-   Putting the file back applies both files.

With `include optional=true`:

```bash
new e8o
main <<'K'
input { keyboard { repeat-rate 40; }; }
include optional=true "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; loaded; probe; grep -o 'optional include not found' $T/inner.log | head -1
echo "-- file created"
echo 'layout { gaps 10; }' >$D/inc.kdl; loaded; probe
echo "-- file deleted"
rm $D/inc.kdl; loaded; probe
```

Output:

```text
validate exit 0
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 575 x 1361
optional include not found
-- file created
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- file deleted
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 575 x 1361
```

**Result:** a missing optional include is not an error. niri logs
`optional include not found`, applies the rest, and reloads when the file
appears or disappears.

## 9. The included file has a syntax error

Running.

```bash
new e9
echo 'layout { gaps 10 ' >$D/inc.kdl
main <<'K'
input { keyboard { repeat-rate 40; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; loaded; probe
echo "-- file fixed"
echo 'layout { gaps 10; }' >$D/inc.kdl; loaded; probe
echo "-- file broken while running"
echo 'layout { gaps 20 ' >$D/inc.kdl; loaded; probe
echo "-- main edited while the include is broken"
sed -i 's/repeat-rate 40/repeat-rate 50/' $D/main.kdl; loaded; probe
echo "-- file fixed"
echo 'layout { gaps 20; }' >$D/inc.kdl; loaded; probe
```

Output:

```text
validate exit 1
"ConfigLoaded":{"failed":true}
repeat-rate 25 repeat-delay 600
window 575 x 1361
-- file fixed
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- file broken while running
"ConfigLoaded":{"failed":true}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- main edited while the include is broken
"ConfigLoaded":{"failed":true}
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- file fixed
"ConfigLoaded":{"failed":false}
repeat-rate 50 repeat-delay 600
window 569 x 1353
```

**Result:** the same as a missing file. At start niri uses the built-in default
config. While running it keeps the last good config and ignores later edits to
the main file. Fixing the include reloads without a restart.

`optional=true` does not help:

```bash
new e9o
echo 'layout { gaps 10 ' >$D/inc.kdl
main <<'K'
input { keyboard { repeat-rate 40; }; }
include optional=true "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; loaded; probe
```

Output:

```text
validate exit 1
"ConfigLoaded":{"failed":true}
repeat-rate 25 repeat-delay 600
window 575 x 1361
```

**Result:** it covers a missing file only.

### A missing program at start

Seen twice by accident, with the same setup but without the `waybar` stand-in
in `$T/bin`: niri started with a missing include, fell back to the default
config (which starts `waybar`), and then **stopped responding** at the first
good reload. `niri msg version` timed out. With the stand-in this did not
happen. The cause was not investigated. To see it, run `rm "$T/bin/waybar"`
before experiment 8, and
stop the inner niri with `kill -9 $IN_PID` when it hangs. This matters for a
Midgard system that has no `waybar` installed.

## 10. The included file changes while niri runs

Running.

```bash
new e10
echo 'layout { gaps 10; }' >$D/inc.kdl
main <<'K'
input { keyboard { repeat-rate 40; }; }
include "inc.kdl"
K
up $D/main.kdl; probe
echo "-- written in place"
echo 'layout { gaps 20; }' >$D/inc.kdl; loaded; probe
echo "-- replaced by rename"
echo 'layout { gaps 30; }' >$D/inc.new; mv $D/inc.new $D/inc.kdl; loaded; probe
echo "-- file included by the include"
echo 'layout { gaps 5; }' >$D/deep.kdl
echo 'include "deep.kdl"' >$D/inc.kdl; loaded; probe
echo 'layout { gaps 50; }' >$D/deep.kdl; loaded; probe
```

Output:

```text
repeat-rate 40 repeat-delay 600
window 584 x 1373
-- written in place
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 569 x 1353
-- replaced by rename
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 554 x 1333
-- file included by the include
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 591 x 1383
"ConfigLoaded":{"failed":false}
repeat-rate 40 repeat-delay 600
window 524 x 1293
```

**Result:** yes, niri reloads it, with no command. This holds for a write in
place, for a replacement by rename, and for a file that the include itself
includes. Each command here waits about a second; the source polls every 500 ms
and compares the modification time and the resolved path.

## 11. A more specific setting against `layout`

Running. In each pair the include sets `gaps 10` and a `fixed 300` default
column width in the global `layout`. The main file sets one of those values in
a more specific place. Each runs with the include after it, then before it.

A `layout` block inside the user's `output` block:

```bash
new e11o
inc <<'K'
layout { gaps 10; default-column-width { fixed 300; }; }
K
main <<'K'
output "winit" { layout { gaps 40; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; window
main <<'K'
include "inc.kdl"
output "winit" { layout { gaps 40; }; }
K
up $D/main.kdl; window
```

Output:

```text
validate exit 0
window 300 x 1313
window 300 x 1313
```

A `layout` block inside a named workspace:

```bash
new e11w
inc <<'K'
layout { gaps 10; default-column-width { fixed 300; }; }
K
main <<'K'
workspace "mine" { layout { gaps 40; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; window
main <<'K'
include "inc.kdl"
workspace "mine" { layout { gaps 40; }; }
K
up $D/main.kdl; window
```

Output:

```text
validate exit 0
window 300 x 1313
window 300 x 1313
```

A window rule with no `match` line, so it applies to every window:

```bash
new e11r
inc <<'K'
layout { gaps 10; default-column-width { fixed 300; }; }
K
main <<'K'
window-rule { default-column-width { fixed 500; }; }
include "inc.kdl"
K
check $D/main.kdl; up $D/main.kdl; window
main <<'K'
include "inc.kdl"
window-rule { default-column-width { fixed 500; }; }
K
up $D/main.kdl; window
```

Output:

```text
validate exit 0
window 500 x 1373
window 500 x 1373
```

**Result:** the more specific setting wins, wherever the `include` line is.

-   Per output and per workspace: the user's `gaps 40` applies (height 1313),
    and the include's width 300 still applies. Only the keys that the specific
    block sets are taken from it.
-   Window rule: the user's width 500 applies over 300, and the include's
    `gaps 10` still applies (height 1373).

Source: window rules can also set `border`, `focus-ring`, `shadow` and other
per-window values. Those were not run.

## Conclusions

### Where the `include` line must be

No place for the line makes every Midgard value apply.

-   For `input`, `layout` and `binds`, the **later** setting wins. The `include`
    line must be **after** the user's settings, so in practice at the end of
    the user's config.
-   For `output`, the **first** block wins. The `include` line must be
    **before** the user's block for the same output.

A single include at the end of the user's config makes Midgard's values apply,
with these exceptions:

-   **An output that the user's config also configures.** Midgard's whole block
    for it is ignored.
-   **A key binding that the user spells differently**, such as `Super+X`
    against Midgard's `Mod+X`, or `Alt+X` where `Mod` is Alt. The user's binding
    wins, because it comes first (experiment 6).
-   **A more specific `layout` setting of the user**: a `layout` block in an
    `output` block or in a named workspace, or a window rule. It beats
    Midgard's global `layout` value wherever the line is (experiment 11).

To cover the first case, Midgard needs either a second include file for outputs
near the top, or it must tell the user that their `output` block takes
priority. A second file near the top would in turn make niri ignore the user's
whole block for that output. That choice belongs to the task that builds the
outputs page. No position of the line covers the third case.

Other rules for the file Midgard writes:

-   Write a file that passes `niri validate`, and replace it by rename. One
    syntax error rejects the user's whole config.
-   Use `include optional=true`, so a removed Midgard file does not break the
    config. niri 26.04 is the first version with `optional` (source).
-   Write `border { on; ... }` when the border should be on.
-   Write an `xkb` block or `struts` **complete**: niri replaces them whole.
    The same holds for a pointer section (source, not run).

### What the user's own config can override

With the `include` line at the end of the user's config:

-   Anything written **after** the line wins over Midgard, for `input`,
    `layout` and `binds`.
-   A `layout` block in the user's `output` block or named workspace, and a
    window rule, win over Midgard's global `layout` even when written
    **before** the line.
-   An `output` block written **before** the line wins over Midgard's block for
    that monitor, whole: no value of Midgard's block applies.
-   Where niri replaces a value whole (`xkb`, `struts`, and by the source the
    pointer sections), Midgard's block also drops the user's earlier values in
    it, including ones Midgard does not manage.

For key bindings:

-   Same spelling: the later one wins, with no error. Midgard's binding replaces
    the user's earlier one silently, so a page that adds a binding should check
    the user's bindings and say what it takes over.
-   `Mod+X` against `Super+X`: both stay and the **first** one wins. With the
    include at the end, the user's `Super+X` beats Midgard's `Mod+X`. niri does
    not report it.
-   An included file cannot remove a binding, only give the same keys another
    action (source, not run: niri has no syntax to unbind).
