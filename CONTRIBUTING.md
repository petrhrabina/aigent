# How to contribute

Aigent is a fork of [Lapce](https://github.com/lapce/lapce). Report what concerns the original editor too in [its issues](https://github.com/lapce/lapce/issues), and what concerns this fork in [ours](https://github.com/petrhrabina/aigent/issues). Search them first to see if it is there already.

A plugin has its own repository, and its bugs belong there.

## Pull requests

- Run `task repo:setup` once after cloning. The commit hook then formats the code, runs Clippy, the checks and the unit tests.
- Every change goes to `main` through a pull request that has passed the whole CI, the UI tests on macOS included.
- `docs/crates.md` tells which crate a change belongs to.
