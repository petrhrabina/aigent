# How to contribute

Aigent is a fork of [Lapce](https://github.com/lapce/lapce). Report what concerns the original editor too in [its issues](https://github.com/lapce/lapce/issues), and what concerns this fork in [ours](https://github.com/petrhrabina/aigent/issues). Search them first to see if it is there already.

A plugin has its own repository, and its bugs belong there.

## Changes

- Run `task repo:setup` once after cloning. The commit hook then formats the code and runs the checks that build nothing. Clippy and the tests run on GitHub for a pull request into `main`.
- Work in a new branch and open a draft pull request, its description is the plan. Marked as ready, it merges into `main` by itself once CI passes.
- `docs/crates.md` tells which crate a change belongs to.
