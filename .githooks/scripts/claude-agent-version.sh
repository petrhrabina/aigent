#!/bin/sh
# Refuses a commit that changes the program in sidecar/claude/ and leaves its version. The version is the
# name of the folder that Aigent unpacks the program to, so two programs may not share one.
#
# Like test-changed.sh it looks at the files of the folder against the last commit, not at the index.
set -eu

manifest=sidecar/claude/package.json
changed=$(git diff --name-only HEAD -- sidecar/claude/src "$manifest" sidecar/claude/bun.lock &&
    git ls-files --others --exclude-standard -- sidecar/claude/src)
[ -n "$changed" ] || exit 0
# The first commit with the program here.
before=$(git show "HEAD:$manifest" 2>/dev/null) || exit 0

BEFORE=$before NOW=$(cat "$manifest") bun -e '
    const [before, now] = [process.env.BEFORE, process.env.NOW].map((it) => JSON.parse(it).version);
    if (Bun.semver.order(now, before) <= 0) {
        console.error(`claude_agent has changed and its version is still ${now}, the last commit has ${before}. Raise it in sidecar/claude/package.json.`);
        process.exit(1);
    }'
