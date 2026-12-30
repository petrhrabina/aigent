#!/bin/sh
# Refuses a commit that changes the program in claude_agent/ and leaves its version. The version is the
# name of the folder that Aigent unpacks the program to, so two programs may not share one.
#
# Like test-changed.sh it looks at the files of the folder against the last commit, not at the index.
set -eu

manifest=claude_agent/package.json
changed=$(git diff --name-only HEAD -- claude_agent/src "$manifest" claude_agent/bun.lock &&
    git ls-files --others --exclude-standard -- claude_agent/src)
[ -n "$changed" ] || exit 0
# The first commit with the program here.
before=$(git show "HEAD:$manifest" 2>/dev/null) || exit 0

BEFORE=$before NOW=$(cat "$manifest") bun -e '
    const [before, now] = [process.env.BEFORE, process.env.NOW].map((it) => JSON.parse(it).version);
    if (Bun.semver.order(now, before) <= 0) {
        console.error(`claude_agent has changed and its version is still ${now}, the last commit has ${before}. Raise it in claude_agent/package.json.`);
        process.exit(1);
    }'
