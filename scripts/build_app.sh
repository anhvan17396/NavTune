#!/bin/zsh
# Builds NavTune.app into ./build, or into the folder given as an argument.
# Set SIGN_IDENTITY="Developer ID Application: ..." to sign for public distribution.
set -euo pipefail
cd "$(dirname "$0")/.."
path+=("$HOME/.cargo/bin")

APP="${1:-build}/NavTune.app"
# A running app whose files are replaced loses its permission to hear the sound of this Mac.
# (Not a pipe: grep stops reading at the first match, and pipefail would count that as a failure.)
if grep -Fxq "${APP:A}/Contents/MacOS/NavTune" <<< "$(ps -axo comm=)"; then
    echo "NavTune is running from $APP. Quit it first, or build into another folder:" >&2
    echo "    $0 build/new" >&2
    exit 1
fi

cargo build --release -p navtune-app

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/NavTune "$APP/Contents/MacOS/NavTune"
cp Resources/Info.plist "$APP/Contents/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do
    /usr/libexec/PlistBuddy -c "Set $key $VERSION" "$APP/Contents/Info.plist"
done
cp Resources/AppIcon.icns THIRD-PARTY-NOTICES.txt "$APP/Contents/Resources/"
cp -R Resources/*.lproj "$APP/Contents/Resources/"

if [[ -n "${SIGN_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$APP"
else
    # Ad-hoc signature: fine on this Mac, other Macs will show a Gatekeeper warning.
    codesign --force --sign - "$APP"
fi

echo "Built $APP ($VERSION)"
