# ivaldi

Customize the Midgard desktop: a graphical app, in the spirit of GNOME Tweaks, for
changing how the whole desktop looks and behaves.

- Program and package: `ivaldi`
- Alias: `midgard-settings`
- App-id: `io.nodetwo.Midgard.Settings`

## Status

There is no window yet. The program answers `--version` and checks page files.

An app describes its settings in a page file, whose format is in
[docs/PAGE-FORMAT.md](docs/PAGE-FORMAT.md). The app's repo can test that file:

```bash
ivaldi check-page panel.toml
```

The exit code is 0 for a valid file, 1 for an invalid one, with one line on stderr for each
problem, and 2 if the file cannot be read or the arguments are wrong. The command needs no
display and reads and writes no settings. See
[Checking a file](docs/PAGE-FORMAT.md#checking-a-file).

Planned: one window that brings together the settings of every part of the desktop,
such as:

- appearance: theme, light or dark mode
- wallpaper: desktop, lock screen and greeter
- panel
- lock screen
- session: idle, sleep and locking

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
