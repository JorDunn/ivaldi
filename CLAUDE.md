# ivaldi — agent instructions

The settings app of Midgard, a Linux desktop environment built in Rust. It lets a user
customize the whole desktop in one window, in the way GNOME Tweaks does for GNOME. The
alias `midgard-settings` is a symlink to the program.

## Commands

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings   # CI gate
cargo fmt --check                           # CI gate
```

## What the app may change

- **It offers what a theme may change:** color, type, geometry, elevation and motion
  values, and the settings that each app documents.
- **It does not offer what Midgard fixes:** layout sizes, what may animate, focus
  visibility, touch targets, the session semaphore and popover rules. A new exception
  needs the maintainer.
- The full rules are in libmidgard: `CLAUDE.md` ("Design language") and
  `design/MIDGARD-STYLE-GUIDE.md`.

## How it works with the other apps

- **The app only writes settings.** Each app reads and follows its own. Never restart,
  signal or reconfigure another app from here.
- Settings are in the shared `config.toml` and `theme.toml`, in the Midgard config folder.
  Read and write them through `midgard-config`. Never add a second set of path rules.
- Users edit these files by hand. A save must keep their comments, and every table and key
  that it does not change.
- Never write to a file that belongs to another program, such as the user's niri config.
- Names follow libmidgard's `docs/NAMING.md`. The app-id is `io.nodetwo.Midgard.Settings`.

## User interface

- Stable iced 0.14 with `libmidgard`, pinned to a release tag. Read the iced source before
  you rely on a widget's behavior.
- Style against the theme's roles, through libmidgard's helpers. Never write a color or a
  size in this repo. If a helper or token is missing, file a `theme-request` issue in
  `MidgardDesktop/libmidgard`.
- Every control works from the keyboard and shows its focus.
- File reads, image decoding and saves stay off the UI thread. A failed save shows a
  message, and the page goes back to the real value.

## Testing

- Unit tests use a temporary folder, never the user's real settings.
- To try the window, run it in a nested niri with a scratch `MIDGARD_CONFIG_DIR`. Never
  test against the real session's settings.
- Never run `sudo`, and never write to the host's `/etc`, `/usr` or `/var`.

## Workflow and releases

- Work is GitHub issues on the "Saola" board. `docs/DISPATCH.md` has this repo's facts.
- One task is one issue, one `task/<issue>-<slug>` branch cut from `dev`, and one PR that is
  squash-merged into `dev`. The PR title is a Conventional Commit.
- The version stays `0.1.0-dev` until the maintainer decides to release. Never bump it, or
  edit `CHANGELOG.md`, by hand.
