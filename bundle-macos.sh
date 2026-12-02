#!/bin/sh
set -eu
cd "$(dirname "$0")"
bundle=${1:-"dist/Mali.app"}
cargo build --release --locked --bin mali
stage=$(mktemp -d)
trap 'rm -rf "$stage"' 0
app="$stage/Mali.app"
mkdir -p "$app/Contents/MacOS"
cp native/Info.plist "$app/Contents/Info.plist"
cp "${CARGO_TARGET_DIR:-target}/release/mali" "$app/Contents/MacOS/mali"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
mkdir -p "$(dirname "$bundle")"
ditto --noextattr --norsrc "$app" "$bundle"
if xattr -p com.apple.FinderInfo "$bundle" >/dev/null 2>&1; then
    xattr -d com.apple.FinderInfo "$bundle"
fi
codesign --verify --strict "$bundle"
