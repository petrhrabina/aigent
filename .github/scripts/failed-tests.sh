#!/bin/sh
# Prints the tests that failed in CI, as JSON for `task test:ci-failed`:
#
#     {"run": 123, "ui": ["a_name"], "other": ["a::path::to::a_name"]}
#
# "ui" are the tests of the app's UI test target, "other" all the rest. The run is the one given
# as the first argument or, without one, the newest run of the current branch that ended as a
# success or a failure. Nothing to run gives empty lists: no run yet, a run that passed, a run
# that failed without a failed test, or GitHub out of reach. Why is said on standard error.
set -eu

note() { echo "ci-failed: $*" >&2; }
nothing() {
    note "$1"
    echo '{"run": null, "ui": [], "other": []}'
    exit 0
}

run=${1:-}
if [ -z "$run" ]; then
    branch=$(git symbolic-ref -q --short HEAD) || nothing "no branch is checked out"
    # A cancelled run, as one that a newer push replaced, says nothing of the tests.
    newest=$(gh run list --workflow ci.yml --branch "$branch" --status completed --limit 30 \
        --json databaseId,conclusion \
        --jq '[.[] | select(.conclusion == "success" or .conclusion == "failure")][0]
              | if . then "\(.databaseId) \(.conclusion)" else "" end') ||
        nothing "warning: GitHub could not be asked for the CI runs of $branch, no test is rerun"
    [ -n "$newest" ] || nothing "no CI run of $branch has finished yet"
    run=${newest% *}
    [ "${newest#* }" = failure ] || nothing "the newest finished CI run of $branch ($run) passed"
fi
case $run in
    *[!0-9]*) note "the run id '$run' is not a number"; exit 2 ;;
esac

log=$(mktemp)
trap 'rm -f "$log"' EXIT
gh run view "$run" --log-failed >"$log" ||
    nothing "warning: the log of the CI run $run could not be read, no test is rerun"

# A line of the log is: job, step, then a time and the text. Cargo names the test target it runs
# before that target's tests. Only names of plain characters are taken: they go on a command line.
failed=$(awk -F '\t' '
    # A colour code starts with the escape character, which the log may spell out as "^[".
    BEGIN { colour = "(" sprintf("%c", 27) "|\\^\\[)\\[[0-9;]*m" }
    {
        if ($1 != job) { job = $1; ui = 0 }
        text = $3
        for (i = 4; i <= NF; i++) text = text "\t" $i
        sub(/^[^ ]* /, "", text)
        gsub(colour, "", text)
        sub(/\r$/, "", text)
    }
    text ~ /^ *(Running|Doc-tests) / { ui = (text ~ /Running tests\/app\/main\.rs /); next }
    text ~ /^test [A-Za-z0-9_:]+ \.\.\. FAILED$/ {
        split(text, words, " ")
        print (ui ? "ui" : "other") " " words[2]
    }' "$log" | sort -u)

list() {
    echo "$failed" | awk -v kind="$1" '
        $1 == kind { printf "%s\"%s\"", (found++ ? ", " : ""), $2 }'
}
count() {
    echo "$failed" | awk -v kind="$1" '$1 == kind { found++ } END { print found + 0 }'
}

note "the CI run $run failed: $(count ui) UI tests and $(count other) other tests are rerun"
[ -n "$failed" ] || note "no failed test is in its log: see 'gh run view $run --log-failed'"
echo "{\"run\": $run, \"ui\": [$(list ui)], \"other\": [$(list other)]}"
