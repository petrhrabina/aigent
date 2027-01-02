---
paths:
  - "*askfile.yml"
  - "sidecar/*/Taskfile.yml"
---

- The root `Taskfile.yml` only puts tasks together from steps, a command belongs to a step in `ci.taskfile.yml`.
- What only GitHub runs belongs to `.github/`, a longer program to a script.
