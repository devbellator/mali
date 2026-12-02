#!/bin/sh
set -eu
destination=${1:?Pass an empty directory for the extracted Sparkle release}
cache="${CARGO_TARGET_DIR:-target}/sparkle"
version=2.9.6
archive="$cache/Sparkle-$version.tar.xz"
digest=52bf9e88cdd972fc0c81501377a880e90d47031bd8ca5462488f843e2609e192
mkdir -p "$cache" "$destination"
verify() {
    actual=$(shasum -a 256 "$1")
    [ "${actual%% *}" = "$digest" ]
}
if ! [ -f "$archive" ] || ! verify "$archive"; then
    download=$(mktemp "$cache/download.XXXXXX")
    trap 'rm -f "$download"' EXIT
    curl --fail --location --silent --show-error --proto '=https' --proto-redir '=https' \
        "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz" -o "$download"
    verify "$download" || { echo "Sparkle archive checksum mismatch." >&2; exit 1; }
    mv -f "$download" "$archive"
fi
tar -xJf "$archive" -C "$destination"
