#!/bin/sh
# Puts Aigent.app together from the built program and signs it, `-` signs it ad hoc.
#
#   sh assets/macos/bundle.sh target/release-lto -
set -eu

build=$1
identity=$2
app=$build/macos/Aigent.app

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -fp assets/macos/Info.plist "$app/Contents/Info.plist"
cp -fp assets/macos/logo.icns "$app/Contents/Resources/aigent.icns"
cp -fp "$build/aigent" "$app/Contents/MacOS"
xattr -cr "$app"
/usr/bin/codesign -vvv --deep --entitlements assets/macos/entitlements.plist --strict --options=runtime --force \
    -s "$identity" "$app"
