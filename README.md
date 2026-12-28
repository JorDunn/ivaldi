# ivaldi

Customize the Midgard desktop: a graphical app, in the spirit of GNOME Tweaks, for
changing how the whole desktop looks and behaves.

- Program and package: `ivaldi`
- Alias: `midgard-settings`
- App-id: `io.nodetwo.Midgard.Settings`

## Status

The settings window has eight pages of its own so far:

- **About**, the page that it opens with, shows the version, the current theme, and the
  choice of mode and reduced motion.
- **Appearance** chooses the look of the whole desktop: one of the installed themes, your
  own included, light, dark or automatic mode, and reduced motion. Each theme has a small
  preview in its own colors. A theme that does not load is listed with the reason.

A choice is saved at once to `theme.toml`, and every Midgard app follows it. Light or dark
is also set for GTK and Qt apps. The About and Appearance pages follow changes that you make
outside the app, also edits of `theme.toml` and new theme files.

The third page, **Wallpaper**, chooses the images in the `[wallpaper]` table of
`config.toml`. The one image of the desktop and the lock screen is `path`. The page shows it
with a preview. **Choose image** opens the desktop's file picker and takes a JPEG, PNG or
WebP image; a file that cannot be read as one is refused with the reason, and nothing
changes. **Remove wallpaper** goes back to the plain background. The desktop, which
[vordr](https://github.com/MidgardDesktop/vordr) draws, changes at once when another file is
chosen, and the lock screen at the next lock. The page says when `[lockscreen]` has a
`wallpaper` of its own, which the lock screen then uses instead.

The same page sets the image of the login screen. A switch, `use_on_login_screen`, gives the
login screen the wallpaper too; without a wallpaper it can only be turned off, and the page
says that a wallpaper chosen while it is on also goes there. **Choose login image** sets an image of its own,
`login_screen_path`, which the login screen uses even when the switch is off, and
**Remove login image** clears it. A login image must be JPEG, PNG or WebP, at most 16 MiB
and at most 7680 pixels on each side; the page also says when the image in force for the
login screen is outside these limits. The page only saves the settings: vordr makes a copy
of the image outside your home folder, and anyone at the login screen can see it without a
password.

The fourth page, **Input**, sets up the keyboard (XKB layout, variant and options, Num Lock,
repeat delay and rate), the touchpad and the mouse, in the `[input]` table of
`config.toml`. A setting that you did not set is not written. The layouts that the system
lists are offered by name, and any other text can be typed. niri takes the `xkb`,
`touchpad` and `mouse` blocks whole: once one value of a block is set here, that block in
your niri config no longer counts, and the page says so. The page also says when niri
does not include `midgard.kdl`, without which these settings have no effect.

The fifth page, **Displays**, sets the resolution and refresh rate, scale, position and
rotation of each monitor that niri reports, and whether it is on, in the `[displays]` table
of `config.toml`. After a change it asks whether to keep it. Without an answer within 15
seconds the previous settings are saved back, and also with **Revert**, when you go to
another page and when you close the window. The last monitor that is on cannot be turned off
here. Settings of a monitor that is not connected stay in the file. Midgard's settings for a
monitor take the place of the whole `output` block that your niri config has for it, and the
page says so before the first change. The page only asks niri which monitors there are; it
never changes one itself.

The sixth page, **Layout**, sets the gaps around windows, when niri centers the focused
column, the width of a new window and the preset column widths, in the `[layout]` table of
`config.toml`. A width is a part of the screen or a fixed number of pixels, and a new window
can also choose its own. A setting that you did not set is not written. An empty list of
preset widths gives niri's own three. The page names the settings of your niri config that
win over it: a `layout` block of a monitor or of a named workspace, a window rule that sets
a column width, and a `layout` setting after the line that includes `midgard.kdl`.

The seventh page, **Key bindings**, lists, adds, changes and removes the bindings in the
`[key-bindings]` table of `config.toml`. Press the keys or type them as niri writes them,
such as `Mod+Shift+Slash`, and choose or type one of niri's actions. The same keys cannot be
saved twice, in any order or spelling, and neither can a key that niri does not know: the
page asks `niri validate`. It names a binding of your niri config that has the same keys,
and says which of the two applies. It cannot remove a binding of niri or of your niri config.

The eighth page, **niri**, shows whether your niri config includes the two files that
Midgard owns: `midgard-outputs.kdl` for the monitors and `midgard.kdl` for everything else.
niri follows Midgard's settings only then. Where a line is missing or in the wrong place,
the page says so, names what is on the wrong side of it and shows the line to add, with a
button that copies it. The page follows your edits and never writes a niri file. It reads
the file that `NIRI_CONFIG` names, or `~/.config/niri/config.kdl`, or
`/etc/niri/config.kdl`. It cannot see a `--config` option that niri was started with.

After these comes a page for each **page file** that an app installs, such as
`/usr/share/midgard/pages/panel.toml`. The page shows that app's settings from the shared
`config.toml`, or their defaults, and follows changes from outside. A change is saved at
once, and only that key changes in the file. An empty field, "Default" in a menu, or
**Reset** removes the key again. If a page file does not load, a page **Page files** at the
end of the list says why. **Browse** opens the desktop's own file picker, so it needs
xdg-desktop-portal with a backend that has one. Without it, type the path.

Under **Your theme**, the Appearance page keeps your own version of the chosen theme. For a
built-in or installed theme, **Make my copy** writes a theme file under the name that you
give, in the `themes` folder of the Midgard config folder, and chooses it. The new file
`extends` the picked theme, so nothing looks different. A theme cannot extend one that
already extends another: the copy of such a theme extends the same one as it does and holds
its changes, so later changes to the picked theme do not reach your copy. For a theme of
your own, the section renames it in its file; Enter or **Save name** saves the name. No
file is replaced or removed, and a theme file that is a link to a file outside your
`themes` folder is not changed.

A theme of your own also has its colors there. Each ground of the theme, and each set of
terminal colors, has a section that says which modes use it; **Show colors** opens it. A
row names the color, gives its key in the theme file, and says where the color in force
comes from: your file, the theme that it is built on, another ground, or Midgard's own
rules. The swatch opens a color picker with alpha, and a scrim's alphas have sliders. A
change is saved to your theme file when it has rested for a moment, and every Midgard app
follows. Only that key is written; your palette and comments stay. **Reset** removes what
your file says, so that the value of the base theme applies again. Contrast warnings are
shown at the colors that they are about, and never stop a save.

Under **Fonts and type sizes**, a theme of your own also has its three font families, chosen
from the installed fonts, the line height that all text shares, and the case of section
labels. Each type role has a part that **Show** opens, with its family (one of the three),
size, weight, tracking and case. A size goes from 1 to 200, and the bar's not below
Midgard's floor of 13; a line height goes from 0.5 to 3. Tracking is saved, but the apps do
not draw it yet. These values are saved and reset as the colors are.

Under **Corners, strokes and shadows**, it has every corner radius and stroke width, and for
each ground the shadow and outline of popovers, overlays and windows. A radius slider goes to
64, and one more step is 999, which gives a pill. A shadow is **None**, or a color, offset and
blur, and **Reset** takes back all of it. The focus ring and the border of the focused window
stay at 2 or more. A shadow that your file writes under a table header of its own cannot be
set to **None** there, nor reset where the base theme has no shadow; the page shows why. One
written with dotted keys (`shadow.color = ...`) cannot be set to **None** either, but
**Reset** works.

Under **Motion**, it has the duration and the easing of hover color changes, popovers, the
wake of the lock and login screens, notifications arriving and leaving, and flashes, each in
a part that **Show** opens. Popovers also have their travel and start scale, and the wake
its start scale. An easing is linear, ease, ease-in, ease-out or ease-in-out. A duration
slider goes to 2000 ms, a travel to 32 px, and a scale from 0.5 to 1.5; a value in your file
past these stays until you change it. While reduced motion is on, the values are saved but
not played, and the section says so. What may animate, the behaviour timings, the session
semaphore's breathing and the popover rules are Midgard's, so the page has no control for
them.

A search field above the page list finds pages by title and by keyword. Everything works
from the keyboard:

| Key | What it does |
|---|---|
| Tab, Shift+Tab | Go to the next or previous control |
| Up, Down, Home, End | Move in the page list |
| Enter, Space | Open the page, or press the button, that has the focus |
| Enter | In the name of a theme: save it |
| Enter, Escape | In a color picker: keep the color, or go back to the one before |
| Arrows, Page Up and Down, Home, End | In a color picker or a slider: change the value |
| Enter, then Up, Down, Enter | In a font picker: choose a font. Typing searches, Escape goes back |
| Left, Right | Change the mode, reduced motion, a role's family or case, or a shadow, on the Appearance page |
| Up, Down | Choose another value in the menu that has the focus. A typed value stays in it |
| Up, Down, then Enter | The same in a menu of the Displays page. Escape goes back |
| Enter, or leaving the field | Save the text in a field |
| Escape, Tab | After **Press keys** on the Key bindings page: stop waiting for the keys |
| Ctrl+F | Go to the search field and select its text |

To add a page, see the top of [`src/pages.rs`](src/pages.rs). A page loads, saves and
follows the user's settings through [`src/store.rs`](src/store.rs), which keeps the file
work off the UI thread and the comments in the files.

An app describes its settings in a page file, whose format is in
[docs/PAGE-FORMAT.md](docs/PAGE-FORMAT.md), with
[the folders](docs/PAGE-FORMAT.md#where-page-files-are-found) that it can be in. The app's
repo can test that file:

```bash
ivaldi check-page panel.toml
```

The exit code is 0 for a valid file, 1 for an invalid one, with one line on stderr for each
problem, and 2 if the file cannot be read or the arguments are wrong. The command needs no
display and reads and writes no settings. See
[Checking a file](docs/PAGE-FORMAT.md#checking-a-file).

Planned: page files in the repos of the apps, and more pages here, for the settings of every
part of the desktop, such as:

- panel
- lock screen
- session: idle, sleep and locking

## The network helper

[`network-helper/`](network-helper) is a second program, `ivaldi-network-helper`: a small
system service that saves network settings for systemd-networkd. It is the only part of
`ivaldi` that writes system files. The bus starts it as root when a page calls it, and
polkit decides about each call. Its interface, its rules and its threat model are in
[docs/NETWORK-HELPER.md](docs/NETWORK-HELPER.md), with a way to
[try it](docs/NETWORK-HELPER.md#tests-and-the-other-root-folder) on a private bus.

The files that install it are in [`contrib/network-helper`](contrib/network-helper).

## Releases

release-plz runs on every push to `main`. While the version in `Cargo.toml` is
`0.1.0-dev`, it does nothing. Remove the `-dev` suffix to make the first release. After
that, release-plz opens a `chore: release` PR with the version bump and changelog, and
merging that PR creates the `v<version>` tag and the GitHub release.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

The list of monitors comes through `niri-ipc`, which is under GPL-3.0-or-later. A built
program contains it, so the program as a whole is under the terms of the GPL.
