# ivaldi

Settings for the Midgard desktop environment.

- Program and package: `ivaldi`
- Alias: `midgard-settings`
- App-id: `io.nodetwo.Midgard.Settings`

## Status

Nothing is implemented yet. The program only answers `--version`.

The plan is a command-line tool first and a settings window later. Wallpaper comes
first (desktop, lock screen and greeter together), then the theme and light or dark
mode.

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
