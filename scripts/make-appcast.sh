#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
archive=${1:-dist/Mali-Mac.zip}
[ "$(basename "$archive")" = Mali-Mac.zip ] && [ -f "$archive" ] || {
    echo "Pass the packaged Mali-Mac.zip." >&2
    exit 1
}
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
sh scripts/fetch-sparkle.sh "$stage/sparkle"
mkdir "$stage/archive" "$stage/check"
cp "$archive" "$stage/archive/Mali-Mac.zip"
ditto -x -k "$stage/archive/Mali-Mac.zip" "$stage/check"
app="$stage/check/Mali.app"
codesign --verify --deep --strict "$app"
plist="$app/Contents/Info.plist"
account=org.quipshell.desktop.mali-updates
bin="$stage/sparkle/bin"
public=$("$bin/generate_keys" --account "$account" -p)
[ "$public" = "$(/usr/libexec/PlistBuddy -c 'Print :SUPublicEDKey' "$plist")" ] || {
    echo "This archive expects a different update signing key." >&2
    exit 1
}
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")
"$bin/generate_appcast" --account "$account" --maximum-deltas 0 \
    --download-url-prefix "https://github.com/devbellator/mali/releases/download/v$version/" "$stage/archive"
feed="$stage/archive/appcast.xml"
[ -s "$feed" ]
"$bin/sign_update" --account "$account" --verify "$feed"
signature=$(xmllint --xpath 'string(/rss/channel/item/enclosure/@*[local-name()="edSignature"])' "$feed")
"$bin/sign_update" --account "$account" --verify "$archive" "$signature"
cp "$feed" "$(dirname "$archive")/appcast.xml"
echo "Publish Mali-Mac.zip and appcast.xml together in release v$version."
