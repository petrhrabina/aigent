#!/bin/sh
# Runs again what has failed in a run of ci.yml, and nothing else.
#
# Arguments: a folder with the artifacts of the run, then the names of the jobs that failed.
set -eu

here=$(dirname "$0")
artifacts=$1
shift

tests() {
    junit=$artifacts/junit-$1/junit.xml
    filter=
    [ ! -f "$junit" ] || filter=$(bun "$here/failed.ts" "$junit")
    # Without a name of a test it did not build, or the examples in the comments failed.
    task test -- --profile ci -E "${filter:-$2}"
}

for job in "$@"; do
    echo "== $job"
    case $job in
        Lint) task checks:static ;;
        Clippy) task checks:lint checks:doc ;;
        Window) tests Window 'package(workbench)' ;;
        Parts)
            tests Parts 'not package(workbench)'
            task test:doc
            ;;
        *)
            echo "verify: no job of ci.yml is called $job" >&2
            exit 1
            ;;
    esac
done
