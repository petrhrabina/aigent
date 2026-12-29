# How to contribute

Aigent is a fork of [Lapce](https://github.com/lapce/lapce). Report what concerns the original editor too in [its issues](https://github.com/lapce/lapce/issues), and what concerns this fork in [ours](https://github.com/petrhrabina/aigent/issues). Search them first to see if it is there already.

A plugin has its own repository, and its bugs belong there.

## Changes

- Run `task repo:setup` once after cloning. The commit hook then formats the code, runs Clippy, the checks and the unit tests.
- A branch is merged into `main` locally, by `git merge`. The merge hook runs `task checks:merge` on the merged code first.
- `docs/crates.md` tells which crate a change belongs to.
