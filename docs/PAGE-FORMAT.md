# Page file format

A page file describes one app's settings. The app ships the file, and `ivaldi`, the
Midgard settings app, draws a page from it. A new setting then needs a change in the app's
page file only, not in `ivaldi`.

This document is the contract between the two, for **schemas 1 and 2** of the format.
Schema 2 is schema 1 plus the key [`step-start`](#integer-and-decimal). The
[README](../README.md) says which parts of `ivaldi` exist so far.

- [A small example](#a-small-example)
- [What a page may offer](#what-a-page-may-offer)
- [The page](#the-page)
- [Controls](#controls)
- [Control types](#control-types)
- [How values are read and saved](#how-values-are-read-and-saved)
- [Where page files are found](#where-page-files-are-found)
- [Versions and unknown keys](#versions-and-unknown-keys)
- [Checking a file](#checking-a-file)
- [Complete example](#complete-example)
- [What schema 1 cannot express](#what-schema-1-cannot-express)

## A small example

```toml
schema = 1
title = "Notifications"
table = "notifications"

[[section]]

[[section.control]]
type = "toggle"
key = "critical-bypasses-dnd"
label = "Show critical notifications during do not disturb"
default = true
```

This page has one control. When the user turns it off, `ivaldi` saves this in the shared
`config.toml`:

```toml
[notifications]
critical-bypasses-dnd = false
```

## What a page may offer

- **Only settings that the app documents**, with the names, values and defaults that the
  app's own code uses.
- **Only the app's own table.** An app never describes another app's settings.
- **Nothing that Midgard fixes**, such as what may animate, focus visibility or touch
  targets. The rules are in [CLAUDE.md](../CLAUDE.md), "What the app may change".
- **No colors or fonts.** Those belong to the theme.

A page file holds no code and no styling. It says what a setting is, and `ivaldi` chooses
the widget and its look. `ivaldi` only writes the setting. It does not restart or signal the
app.

## The page

A page file is a TOML file in UTF-8, of 128 KiB or less. These keys are at the top, before
the first `[[section]]`:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `schema` | integer | yes | The [version of this format](#versions-and-unknown-keys): `1` or `2` |
| `title` | text | yes | The page's name, in the page list and at the top of the page |
| `table` | string | yes | The app's table in `config.toml`, such as `"panel"` |
| `help` | text | no | A short introduction, shown under the title |
| `keywords` | array of text | no | More words that find the page in the search |
| `section` | array of tables | yes, at least one | The groups of controls, written as `[[section]]` |

The search matches `title` and `keywords`, without regard to case. It does not look at
labels, so put the words that a user may search for in `keywords`.

Each `[[section]]` has:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `title` | text | no | A heading above the group |
| `help` | text | no | A short text under the heading |
| `control` | array of tables | yes, at least one | The controls, written as `[[section.control]]` |

A `[[section.control]]` belongs to the last `[[section]]` above it. Sections and controls
are drawn in the order of the file.

**Text** in these tables means a string to show to the user. It is plain text without
markup. It must not be blank, and it must not contain a line break or another control
character. To split a long text over several lines of the file, end each line of a `"""`
string with a backslash:

```toml
help = """\
    The daemon reads this once, at start. \
    Log out and in again to apply a change."""
```

## Controls

Each control sets one key. Every control type has these keys:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `type` | string | yes | One of the [control types](#control-types) |
| `key` | string | yes | The key to set, inside the page's `table` |
| `label` | text | yes | The setting's name |
| `help` | text | no | What the setting does |
| `default` | depends on the type | see [Default and unset](#default-and-unset) | The value the app uses when the key is not set |
| `unset-label` | text | no | What to show for a key that is not set and has no `default` |

If a change does not apply at once in the running app, the `help` of the control, its section
or the page must say when it does.

### Table and key

`table` is one name. `key` is a name, or several names joined by dots for a nested table.
Each name has only ASCII letters, digits, `-` and `_`, and is written exactly as the app
reads it.

| `table` | `key` | What is saved |
|---|---|---|
| `"panel"` | `"edge"` | `edge` in `[panel]` |
| `"panel"` | `"window-title.max-chars"` | `max-chars` in `[panel.window-title]` |

A key may appear only once in a page file. A key also cannot be the table of another one:
`window-title` and `window-title.max-chars` in the same file are an error.

### Default and unset

A key that is missing from `config.toml` is **unset**, and the app then uses its own
default. The page file tells `ivaldi` what that default is:

- **The default is a fixed value:** give it as `default`. The control shows it while the
  key is unset.
- **There is no fixed value**, because the default comes from the theme, or because unset
  means "off": leave out `default`. The control then shows `unset-label`, or a general text
  such as "Not set" without one. `toggle` and `list` cannot show this, so they always need
  a `default`.

A `default` that is a string must not contain a line break or another control character.

`unset-label` together with `default` is an error.

**A number without a `default`** has no number to step from, so its + and - buttons count
from 0. Where 0 is far from what the app does while the key is unset, such as a height that
comes from the theme, give [`step-start`](#integer-and-decimal) (schema 2) a number near
it. It is not a default: the control still shows as unset, and nothing is saved until the
user changes it. It is a fixed number, so it does not follow the theme.

The user can return every control to unset. `ivaldi` then removes the key from
`config.toml`. It never writes `default` there on its own.

For example, a timeout that is off when the key is missing:

```toml
[[section.control]]
type = "integer"
key = "idle.lock-after-secs"
label = "Lock when idle for"
unit = "seconds"
min = 1
step = 60
unset-label = "Never"
```

## Control types

| `type` | For | TOML value it saves | Example | `default` |
|---|---|---|---|---|
| `toggle` | On or off | boolean | `true` | required |
| `choice` | One of several values | string | `"top"` | optional |
| `integer` | A whole number | integer | `50` | optional |
| `decimal` | A number with a fraction | float | `18.0` | optional |
| `text` | A line of text, such as a command | string | `"fuzzel"` | optional |
| `file` | The path of a file | string | `"~/me.png"` | optional |
| `folder` | The path of a folder | string | `"/srv/captures"` | optional |
| `list` | Several values in an order | array of strings | `["clock", "tray"]` | required |

`default` has the type that the control saves. For `decimal` it may also be an integer.

The sections below give the keys that a type has beside the common ones. A key that does
not belong to the control's type is an error.

### `toggle`

No other keys.

### `choice`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `choices` | array of tables | yes, at least one | The values to choose from, in order |
| `custom` | boolean | no, `false` | The user may also type another value |

Each entry of `choices` has two required keys: `value`, the string that is saved, and
`label`, the text that the user sees. A `value` must not be empty, must not contain a line break or another control
character, and may appear only once.

`default` must be one of the values. With `custom = true` it may be any string that is not
empty and is one line.

```toml
[[section.control]]
type = "choice"
key = "mark"
label = "Logo"
help = "For your own image, type file: and the path of an SVG file."
default = "builtin:mannaz"
custom = true
choices = [
    { value = "builtin:mannaz", label = "Mannaz rune" },
    { value = "none", label = "No logo" },
]
```

### `integer` and `decimal`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `min` | number | no | The lowest value allowed |
| `max` | number | no | The highest value allowed |
| `step` | number | no | How much one press changes the value: `1` for `integer` and `0.1` for `decimal` if left out |
| `step-start` | number | no | **Schema 2.** Where the steps of an unset number start: the first press goes one `step` up or down from it |
| `unit` | text | no | Shown after the number, such as `"px"` |

- For `integer`, `min`, `max`, `step` and `step-start` are integers. For `decimal`, each may
  be an integer or a float. `inf` and `nan` are not allowed.
- `min` and `max` are themselves allowed values. `min` must be lower than `max`, and `step`
  must be above 0.
- `default` and `step-start` must be inside the range.
- `step-start` together with `default` is an error. It also counts in place of a value in
  the file that is not a number of the control's type, such as text, or a fraction for an
  `integer`.
- `step` does not limit the value: the user can type a value between two steps.
- Leave out `min` or `max` only if the app has no such limit.

`decimal` always saves a float, so a user who types 18 gets `18.0`. Use `integer` if the app
accepts only whole numbers.

### `text`

No other keys. The value is one line. A `default` must not be empty.

### `file` and `folder`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `extensions` | array of strings | no | `file` only: the file types that the file picker offers, such as `["png", "jpg"]`, in lowercase and without a dot |

`extensions` has at least one entry, and each entry has only lowercase ASCII letters and
digits. Leave the key out to offer every file.

A path starts with `/`, or with `~/` for the user's home folder. `ivaldi` refuses any other
path. The picker saves a path that starts with `/`, and a typed path is saved as typed, so
the app must expand `~/` itself. `default` follows the same rule.

`ivaldi` does not check that the path exists, and `extensions` does not limit a typed path.

### `list`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `choices` | array of tables | yes, at least one | The values that can be in the list, as for `choice` |

The user adds, removes and reorders entries. Each value can be in the list once.

`default` is an array of values from `choices`, each at most once. It may be empty. An empty
list is saved as `[]`, which is not the same as unset.

## How values are read and saved

- **The file is the shared `config.toml`**, which `ivaldi` finds with `midgard-config`, in
  the same way as every Midgard app.
- **A change is saved at once.** Typed text, paths and numbers are saved when the user
  presses Enter or leaves the field, not at each letter.
- **A save changes one key.** Comments, other keys and other tables stay as they are. A
  missing file or table is created.
- **An empty field means unset.** Emptying a text, path, number or custom value removes the
  key. `ivaldi` never saves an empty string.
- **A typed value of a `custom` choice stays in the menu** while the page is open, so that
  choosing another value does not lose it.
- **A value that does not fit is not repaired.** It may have the wrong type, be out of
  range, or not be in `choices`. `ivaldi` shows that it does not fit, and leaves it in the
  file until the user changes that control. Typed text that does not fit is not saved: it
  stays in the field with the reason, until the user corrects it or opens another page. In
  a `list`, entries that are not in `choices` are shown and kept until the user removes
  them. An integer fits a `decimal`.
- **A failed save shows a message**, and the control returns to the value in the file.

## Where page files are found

The first folder is the user's, and the others are the system's:

1. `$XDG_DATA_HOME/midgard/pages`, by default `~/.local/share/midgard/pages`
2. `midgard/pages` in each folder of `$XDG_DATA_DIRS`, in order, by default
   `/usr/local/share/midgard/pages` and then `/usr/share/midgard/pages`

A variable that is set to the empty string counts as unset. An app's package installs its
page file in `/usr/share/midgard/pages`.

This is the order that themes use, without their first folder: page files are not read from
the Midgard config folder, because they are app data and not settings.

**The name** is `<function>.toml`. It says what the app does and not what it is called, as
in libmidgard's
[NAMING.md](https://github.com/MidgardDesktop/libmidgard/blob/main/docs/NAMING.md), and is normally
the same as `table`: the panel ships `panel.toml`. It has only lowercase ASCII letters,
digits and `-` before `.toml`. Files with other names and files in subfolders are ignored.

**When two folders have a file with the same name, the first one wins.** The files are not
merged. If the first one is invalid or has a newer `schema`, the later one is not used in
its place.

**An entry that has the name of a page file and is no file counts as an invalid one**, such
as a folder, a device, a named pipe or a link to nothing. `ivaldi` reports it, and it also
hides a later file with its name. A link to a file is read as that file.

`ivaldi` looks for page files once, at start. To try a changed page, put a copy in the user
folder and start `ivaldi` again.

A page file never replaces a page that is built into `ivaldi`, whatever its name is. In the
page list, the pages of page files come after the built-in ones, in the order of their
titles.

## Versions and unknown keys

`schema` is one whole number. It goes up with every change to the format that an older
`ivaldi` could not read, which includes a new key or a new control type.

| `schema` | What it has |
|---|---|
| `1` | Everything in this document that is not marked as newer |
| `2` | Schema 1, and `step-start` for `integer` and `decimal` |

Older versions of `ivaldi`, which read only schema 1, do not load a schema 2 page at all.

| The file has | What happens |
|---|---|
| A `schema` that this `ivaldi` knows | The file is read by the rules of that schema. A new `ivaldi` still reads every older one |
| A newer `schema` | The file is not loaded. The message names both versions, and nothing else in the file is checked |
| No `schema`, or one that is not an integer of 1 or more | The file is invalid |
| An unknown key, in any table | The file is invalid. Its schema has no such key, so it is a mistake. `step-start` is such a key in schema 1 |

An invalid file is not loaded, not even in part, and the other pages still work. `ivaldi`
reports the reason on stderr, and on a page **Page files** at the end of the page list.

An app should use the lowest `schema` that has what its page needs.

## Checking a file

```bash
ivaldi check-page <file>
```

The command applies every rule in this document to the contents of the file. A file that
passes also loads in the window. It opens no window, and reads and writes no user settings.
A named pipe that nothing opens for writing within one second counts as unreadable.

| Exit code | Meaning | stderr |
|---|---|---|
| 0 | The file is valid | Nothing |
| 1 | The file is invalid | One line for each problem |
| 2 | The check could not run: the file is missing or unreadable, or the arguments are wrong | A message |

Each problem is one line that names the file as it was given, the line in it where that is
known, and the key at fault:

```text
<file>:<line>: <message>
<file>: <message>
```

A file that is not UTF-8 or not valid TOML is invalid, so the exit code is 1. It gives a
single problem, because nothing after it can be read. So does a file with a newer `schema`. The wording of the messages may change, so a test
should rely only on the exit code and on this form.

The command does not check the file's name or folder. It also cannot know whether the app
reads the keys, or whether the defaults are right. The app's own tests have to compare those
with its code.

## Complete example

A page for an app that does not exist. It has every control type and passes the check.

```toml
schema = 1
title = "Example"
table = "example"
help = "Settings of the example app."
keywords = ["sample", "demo", "wallpaper", "volume"]

[[section]]
title = "Appearance"

[[section.control]]
type = "choice"
key = "edge"
label = "Screen edge"
help = "Where the bar sits."
default = "top"
choices = [
    { value = "top", label = "Top" },
    { value = "bottom", label = "Bottom" },
]

[[section.control]]
type = "choice"
key = "icon"
label = "Icon"
help = "Choose an icon, or type file: and the path of an SVG file."
default = "builtin:star"
custom = true
choices = [
    { value = "builtin:star", label = "Star" },
    { value = "builtin:moon", label = "Moon" },
    { value = "none", label = "No icon" },
]

[[section.control]]
type = "decimal"
key = "height"
label = "Height"
unit = "px"
min = 1
step = 1
unset-label = "Set by the theme"

[[section.control]]
type = "list"
key = "modules"
label = "Modules"
help = "Shown from left to right."
default = ["clock", "tray"]
choices = [
    { value = "clock", label = "Clock" },
    { value = "volume", label = "Volume" },
    { value = "tray", label = "Tray" },
]

[[section.control]]
type = "integer"
key = "title.max-chars"
label = "Longest window title"
help = "A longer title is cut."
unit = "characters"
min = 1
default = 50

[[section]]
title = "Behavior"
help = "The app reads these settings once, at start."

[[section.control]]
type = "toggle"
key = "sounds"
label = "Play sounds"
default = true

[[section.control]]
type = "decimal"
key = "sound-delay"
label = "Sound delay"
unit = "seconds"
min = -5.0
max = 5.0
step = 0.01
default = 0.0

[[section.control]]
type = "integer"
key = "idle.lock-after-secs"
label = "Lock when idle for"
unit = "seconds"
min = 1
step = 60
unset-label = "Never"

[[section.control]]
type = "text"
key = "launcher"
label = "Launcher command"
help = "The program and its arguments, separated by spaces."
default = "fuzzel"

[[section]]
title = "Files"

[[section.control]]
type = "file"
key = "wallpaper"
label = "Wallpaper"
extensions = ["png", "jpg", "jpeg", "webp"]
unset-label = "Plain background"

[[section.control]]
type = "folder"
key = "save-dir"
label = "Save pictures in"
default = "~/Pictures"
```

After the user picks the bottom edge, takes the clock out of the modules, sets the title
length to 40 and the height to 44, the shared `config.toml` holds:

```toml
[example]
edge = "bottom"
modules = ["tray"]
height = 44.0

[example.title]
max-chars = 40
```

## What schema 1 cannot express

- Arrays of tables, such as a list of servers with a name and an address each.
- A list of free text, or a key that takes a string or an array.
- A setting for which an empty string has a meaning of its own.
- A control that is shown or enabled only when another one has a certain value. Say it in
  `help` instead.
- Translated text.

Schema 2 cannot express these either. Leave such a setting out of the page. The user can
still set it in `config.toml` by hand.
