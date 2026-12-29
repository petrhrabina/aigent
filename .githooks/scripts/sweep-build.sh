#!/bin/sh
# Keeps the target/ of this folder small. Cargo never deletes what it has built, and each change of
# our crates leaves another copy of them there.
#
#   sweep-build.sh        cleans when target/ is over the limit or the disk is nearly full
#   sweep-build.sh low    cleans only when the disk is nearly full
#
# Our crates go, and the built libraries stay: those take the longest to build and rarely change.
# When that is not enough, all goes. What is not of the daily work goes after three days without use.
#
# Run it by one-build.sh, so that nothing is deleted under a build.
set -eu

# In GB. A clean build of `checks` has 14, and each new dependency adds another set of test programs.
LIMIT=25
# With less space than this on the disk it cleans whatever the size is.
FREE=40

note() { echo "sweep-build: $*" >&2; }
free() { df -g . | awk 'NR == 2 { print $4 }'; }
size() { du -cxg target/checks target/fastdev 2>/dev/null | awk 'END { print $1 + 0 }'; }

cd "$(git rev-parse --show-toplevel)"
[ -d target ] || exit 0
before=$(free)
[ "${1:-}" != low ] || [ "$before" -lt "$FREE" ] || exit 0

for name in debug debugging release release-local release-lto rust-analyzer flycheck0 crates-analysis \
    llvm-cov-target miri mutants; do
    folder=target/$name
    [ -d "$folder" ] || continue
    [ -z "$(find "$folder" -maxdepth 2 -mtime -3 | head -1)" ] || continue
    rm -rf "$folder"
    note "deleted $folder, it was not used for three days"
done

if [ "$before" -ge "$FREE" ] && [ "$(size)" -le "$LIMIT" ]; then
    exit 0
fi
for profile in checks fastdev; do
    cargo clean --quiet --workspace --profile "$profile"
done
if [ "$(size)" -gt "$LIMIT" ]; then
    for profile in checks fastdev; do
        cargo clean --quiet --profile "$profile"
    done
fi
note "cleaned target/, there was $before GB free on the disk and now it is $(free) GB"
