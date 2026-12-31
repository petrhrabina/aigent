# Writes .github/workflows/mutants.yml from the list of cargo-mutants, see `task test:mutants:workflow`.

# How many crates go at once and how many parts of one. GitHub gives twenty computers, some are left for CI.
8 as $lanes
| 2 as $parts_at_once
# How many mutants one computer tries. It has six hours, and one that no test notices takes about five minutes.
| 60 as $each

# It calls Objective-C, and the tests run on Linux.
| map(select(.package != "app"))
| group_by(.package)
| map({ name: .[0].package, count: length })
# The longest first, always to the lane with the least work.
| sort_by(-.count, .name)
| reduce .[] as $crate ([range($lanes) | { count: 0, crates: [] }];
    (to_entries | min_by(.value.count).key) as $lane
    | .[$lane].crates += [$crate + { after: .[$lane].crates[-1].name }]
    | .[$lane].count += $crate.count)
| map(.crates[])
| sort_by(.name)

| "# Made by `task test:mutants:workflow` from the folder crates/, do not change it by hand.
#
# Breaks the code on purpose and lists what no test noticed (cargo-mutants), with one job for each crate. It
# takes many hours, so it is only started by hand. What one job does: mutants-crate.yml. A job waits for
# another one only so that computers are left for CI.
name: Mutants

on:
  workflow_dispatch:
    inputs:
      crate:
        description: Only this crate. All of them when it is empty.
      base:
        description: Only the lines changed since this commit. The whole code when it is empty.

permissions:
  contents: read

jobs:
  # A test that fails without any mutant would seem to have noticed them all.
  tests:
    name: CI has passed
    runs-on: ubuntu-latest
    timeout-minutes: 5
    permissions:
      actions: read
    steps:
      - run: gh run list --workflow ci.yml --commit \"$GITHUB_SHA\" --status success --json url --jq '.[0].url' | grep .
        env:
          GH_TOKEN: ${{ github.token }}
          GH_REPO: ${{ github.repository }}",
  (.[]
    | ([.count / $each | ceil | range(.)] | map(tostring) | join(", ")) as $parts
    | "  \(.name):",
      "    needs: [\(["tests", .after // empty] | join(", "))]",
      "    if: \"!cancelled() && needs.tests.result == 'success' && contains(fromJson('[\\\"\\\", \\\"\(.name)\\\"]'), inputs.crate)\"",
      "    strategy:",
      "      fail-fast: false",
      "      max-parallel: \($parts_at_once)",
      "      matrix:",
      "        part: [\($parts)]",
      "    uses: ./.github/workflows/mutants-crate.yml",
      "    with:",
      "      crate: \(.name)",
      "      part: ${{ matrix.part }}/\(.count / $each | ceil)",
      "      base: ${{ inputs.base }}")
