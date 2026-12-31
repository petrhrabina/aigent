# Writes .github/workflows/mutants.yml from the list of cargo-mutants, see `task test:mutants:workflow`.

# How many jobs go at once. GitHub gives five computers with macOS, one is left for CI.
4 as $lanes
# How many mutants one computer tries. It has six hours, and one that no test notices takes about five minutes.
| 60 as $each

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
# takes days, so it is only started by hand. What one job does: mutants-crate.yml. A job waits for another one
# only so that computers are left for CI.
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

jobs:",
  (.[]
    | ([.count / $each | ceil | range(.)] | map(tostring) | join(", ")) as $parts
    | "  \(.name):",
      (.after // empty | "    needs: \(.)"),
      "    if: \"!cancelled() && contains(fromJson('[\\\"\\\", \\\"\(.name)\\\"]'), inputs.crate)\"",
      "    strategy:",
      "      fail-fast: false",
      "      max-parallel: 1",
      "      matrix:",
      "        part: [\($parts)]",
      "    uses: ./.github/workflows/mutants-crate.yml",
      "    with:",
      "      crate: \(.name)",
      "      part: ${{ matrix.part }}/\(.count / $each | ceil)",
      "      base: ${{ inputs.base }}")
