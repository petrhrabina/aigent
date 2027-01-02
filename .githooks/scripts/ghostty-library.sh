#!/bin/sh
# Gets libghostty-vt by the authors of Ghostty into lib/ghostty-vt, where .cargo/config.toml reads it. It is ready for
# macOS alone. On Linux, where GitHub runs the tests, it is built from source with the options of build.rs in
# libghostty-vt-sys. A new version is changed here and in Cargo.toml.
set -eu

VERSION=1.1.0
MACOS=b5f38b438b152a9814ecb17b97b8303e61a56533613034f4486af4395def236a
LINUX=e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570

cd "$(git rev-parse --show-toplevel)"
folder=$PWD/lib/ghostty-vt
case $(uname) in
    Darwin) digest=$MACOS file=ghostty-vt-$VERSION.xcframework.zip ;;
    *) digest=$LINUX file=libghostty-vt-$VERSION.tar.gz ;;
esac
[ "$(cat "$folder/version" 2>/dev/null)" != "$digest" ] || exit 0

if [ "$(uname)" != Darwin ] && ! command -v zig >/dev/null; then
    echo "ghostty-library: Zig 0.17 is missing: https://ziglang.org/download" >&2
    exit 1
fi

download=$folder/download
trap 'rm -rf "$download"' EXIT
rm -rf "$folder"
mkdir -p "$download" "$folder/lib"
curl --fail --location --silent --show-error --output "$download/$file" \
    "https://release.files.ghostty.org/libghostty-vt/$VERSION/$file"
echo "$digest  $download/$file" | shasum --algorithm 256 --check --quiet

if [ "$(uname)" = Darwin ]; then
    unzip -q "$download/$file" -d "$download"
    framework=$download/ghostty-vt.xcframework/macos-arm64_x86_64
    # The compiler of Rust does not take a library for two processors at once.
    lipo -thin "$(uname -m)" -output "$folder/lib/libghostty-vt.a" "$framework/libghostty-vt.a"
    mv "$framework/Headers" "$folder/include"
else
    tar -xzf "$download/$file" -C "$download"
    cd "$download/libghostty-vt-$VERSION"
    zig build -Demit-lib-vt=true -Doptimize=ReleaseFast -Dcpu=baseline -Demit-xcframework=false \
        -Dapp-runtime=none --prefix "$folder"
fi
# Last, so that a broken run is not taken for a ready library.
echo "$digest" >"$folder/version"
