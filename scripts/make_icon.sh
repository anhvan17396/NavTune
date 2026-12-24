#!/bin/zsh
# Draws Resources/AppIcon.icns from the logo inside the app. Run it after changing the logo.
set -euo pipefail
cd "$(dirname "$0")/.."
path+=("$HOME/.cargo/bin")

FOLDER="$(mktemp -d)"
cargo run --release -p navtune-app -- --app-icon "$FOLDER/AppIcon.iconset"
iconutil -c icns "$FOLDER/AppIcon.iconset" -o Resources/AppIcon.icns
rm -rf "$FOLDER"

echo "Drew Resources/AppIcon.icns"
