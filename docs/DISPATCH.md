# Dispatch

Repo-specific settings for the GitHub issue-and-PR workflow. The loop itself
lives in the `github-orchestrator` skill; keep only this repo's facts here.

## Board

-   Owner: MidgardDesktop
-   Project: 1
-   Repo: MidgardDesktop/ivaldi
-   Promotion: epic
-   Waiting: #5

<!-- Optional: once the launch sign-off issue exists, name it as a list
item here, `Launch: #<n>`. Every placeholder issue (content or a value a
merged task left as a marked placeholder) is then linked so it blocks that
issue. -->

## Branches

-   Integration: dev
-   Release: main
-   Release merge: confirm

## Gate

-   Read first: CLAUDE.md

<!-- The gate below is the light local gate: the static checks and the fast
tests every task runs before every push. The heavy suites run in CI on the
push to the integration branch after each merge, and a task PR runs only
the light checks. Keep a suite here until CI runs it (in
`.github/workflows/local-checks.yml` when it is not in the managed
ci.yml); then trim it from this block. -->

<!-- Optional: list the ignored files the gate builds, which the worktree
sweep may delete with a finished worktree, as a list item under this
section, for example `Regenerable: static/js/app.js, dist/` (comma-separated,
relative to the repo root). Without it only caches, venvs and build
directories count as rebuildable. -->

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Labels

| Label        | Meaning                                   |
| ------------ | ----------------------------------------- |
| `lock:cargo` | Changes `Cargo.toml` or `Cargo.lock`.     |
| `lock:pages` | Changes the page registry, `src/pages.rs`. |
| `lock:theme-editor` | Changes the theme editor section, `src/pages/appearance/editor.rs`. |

## Needs human

<!-- What only the maintainer can do or give, one bullet each, or `None`.
Start a bullet with `content:` for content or values the code only needs a
slot for (legal text, prices, a policy version): agents build those with a
marked placeholder and never park on them. Any other bullet (or one
starting `action:`) is an action or approval, such as credentials, a vendor
approval, a legal review or a real-device check, and parks a task that
cannot proceed without it. The two house categories below park in every
repo whatever this list says; they are written here so the list is
complete. -->

-   action: a setting that goes past what Midgard lets a user change (`CLAUDE.md`,
    "What the app may change");
-   action: anything that needs `sudo`, or that writes a system file;
-   action: dropping the `-dev` suffix from the version, which starts releases;
-   action: recurring automation (CI workflows, cron jobs, hooks, scheduled tasks);
-   action: outward-facing actions beyond the task's own branch and PR (releases, publishing, messages, production changes).

## Sibling repos

| Repo                 | Path                           | Worked by          |
| -------------------- | ------------------------------ | ------------------ |
| `MidgardDesktop/libmidgard` | `~/Developer/saola-theme`      | `saola-theme`      |
| `MidgardDesktop/vordr`      | `~/Developer/saola-session`    | `saola-session`    |
| `MidgardDesktop/gleipnir`   | `~/Developer/saola-lockscreen` | `saola-lockscreen` |

## Release notes

-   release-plz runs only on `main`, and does nothing while the version in
    `Cargo.toml` ends in `-dev`. After that, a push there that holds a `feat`,
    `fix`, `perf` or breaking commit makes it open or update its
    `chore: release` PR. Merging that PR creates the `v*` tag. Never bump the
    version or edit `CHANGELOG.md` by hand.
-   Jordan merges the `dev` to `main` release PR with a merge commit, and then
    the `chore: release` PR. Level `dev` with `main` once the tag exists.
