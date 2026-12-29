---
title: Fold of Large Files in Diffs - Zed fork
description: A diff view opens a very large file folded.
---

# Fold of Large Files in Diffs

A diff view folds a large file when it shows the file for the first time. A click on the file header expands the file. This prevents a freeze of Zed on files with very long lines.

## When a File Is Large {#limits}

A file is large when its hunks:

- change more than 2000 rows, or
- change a line longer than 1000 characters, or
- delete more than 256 KB.

A refresh does not fold a file again after the user expands it.

## Code {#code}

- `crates/git_ui/src/large_diff_fold.rs`
- The hook is in `register_buffer` in `crates/git_ui/src/diff_multibuffer.rs`. Only this function knows when a file is new in the view.
- Hooks: `git grep -n "// fork: large diff fold"`.

## Tests {#tests}

Unit tests check the size limits. A project diff test checks that a large file starts folded and a small file does not.
