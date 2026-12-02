#!/bin/sh
set -eu
cd "$(dirname "$0")"
notarize=false
if [ "${1:-}" = "--notarize" ]; then
    notarize=true
    shift
    : "${MALI_SIGN_IDENTITY:?Set MALI_SIGN_IDENTITY to your Developer ID Application certificate name}"
    : "${MALI_NOTARY_PROFILE:?Set MALI_NOTARY_PROFILE to your notarytool Keychain profile}"
    case "$MALI_SIGN_IDENTITY" in
        "Developer ID Application: "*) ;;
        *) echo "Use a Developer ID Application certificate." >&2; exit 1 ;;
    esac
    if ! security find-identity -v -p codesigning | grep -Fq "\"$MALI_SIGN_IDENTITY\""; then
        echo "This Keychain has no valid matching Developer ID Application signing identity." >&2
        exit 1
    fi
fi
[ "$#" -le 1 ] || { echo "Usage: $0 [--notarize] [path/to/Mali.app]" >&2; exit 1; }
bundle=${1:-dist/Mali.app}
parent=$(dirname "$bundle")
mkdir -p "$parent"
if [ -e "$bundle" ] && [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$bundle/Contents/Info.plist")" != "org.quipshell.desktop" ]; then
    echo "Choose a Mali app bundle as the output." >&2
    exit 1
fi
stage=$(mktemp -d)
output=$(mktemp -d "$parent/.mali-release.XXXXXX")
trap 'rm -rf "$stage" "$output"' EXIT
sh scripts/fetch-sparkle.sh "$stage/sparkle"
MACOSX_DEPLOYMENT_TARGET=$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' native/Info.plist)
export MACOSX_DEPLOYMENT_TARGET
MALI_SPARKLE_DIR="$stage/sparkle" cargo build --release --locked --bin mali
app="$stage/Mali.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"
cp -X native/Info.plist "$app/Contents/Info.plist"
cp -X "${CARGO_TARGET_DIR:-target}/release/mali" "$app/Contents/MacOS/mali"
framework="$app/Contents/Frameworks/Sparkle.framework"
ditto "$stage/sparkle/Sparkle.framework" "$framework"
cp -X "$stage/sparkle/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE"
if "$notarize"; then
    sign_helper() { codesign --force --options runtime --timestamp --sign "$MALI_SIGN_IDENTITY" "$@"; }
    helpers="$framework/Versions/Current"
    sign_helper "$helpers/XPCServices/Installer.xpc"
    sign_helper --preserve-metadata=entitlements "$helpers/XPCServices/Downloader.xpc"
    sign_helper "$helpers/Autoupdate"
    sign_helper "$helpers/Updater.app"
    sign_helper "$framework"
    codesign --force --options runtime --timestamp --entitlements native/entitlements.plist --sign "$MALI_SIGN_IDENTITY" "$app"
    codesign --verify --strict --verbose "$app"
    ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/submission.zip"
    xcrun notarytool submit "$stage/submission.zip" --keychain-profile "$MALI_NOTARY_PROFILE" --wait --output-format plist > "$stage/receipt.plist"
    if [ "$(/usr/libexec/PlistBuddy -c 'Print :status' "$stage/receipt.plist")" != "Accepted" ]; then
        echo "Apple did not accept the submission. Retrieve the notarytool log for this submission:" >&2
        /usr/libexec/PlistBuddy -c 'Print :id' "$stage/receipt.plist" >&2
        exit 1
    fi
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    spctl --assess --type execute --verbose=2 "$app"
else
    codesign --force --sign - "$app"
fi
codesign --verify --deep --strict "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$output/Mali-Mac.zip"
mkdir "$stage/check"
ditto -x -k "$output/Mali-Mac.zip" "$stage/check"
codesign --verify --deep --strict "$stage/check/Mali.app"
if "$notarize"; then
    xcrun stapler validate "$stage/check/Mali.app"
    spctl --assess --type execute --verbose=2 "$stage/check/Mali.app"
fi
ditto "$stage/check/Mali.app" "$output/Mali.app"
# File providers may attach FinderInfo to the local copy. The archive was checked in isolation.
codesign --verify "$output/Mali.app"
if "$notarize"; then xcrun stapler validate "$output/Mali.app"; fi
if [ -e "$bundle" ]; then mv "$bundle" "$output/previous.app"; fi
if ! mv "$output/Mali.app" "$bundle"; then
    if [ -e "$output/previous.app" ]; then mv "$output/previous.app" "$bundle"; fi
    exit 1
fi
mv -f "$output/Mali-Mac.zip" "$parent/Mali-Mac.zip"
echo "Built $bundle and $parent/Mali-Mac.zip"
