#!/usr/bin/env bash
# Wrap the signed All-in-One bundle in a drag-to-Applications disk image.
set -euo pipefail

app="${1:?usage: package-desktop-dmg.sh APP OUTPUT.dmg}"
output="${2:?missing output DMG}"
if [[ ! -x "$app/Contents/MacOS/moltis" ]]; then
  echo "All-in-One DMG requires the bundled moltis daemon" >&2
  exit 1
fi
if [[ -n "${DESKTOP_SIGN_IDENTITY:-}" && -e "$app/Contents/Resources/MoltisGuestAgent.img" ]]; then
  echo "Diagnostic guest media cannot be distributed" >&2
  exit 1
fi
# A launcher script can be executable and signed yet depend on a Homebrew prefix.
lipo -archs "$app/Contents/MacOS/moltis"
codesign --verify --strict --deep "$app"

# Stage beside the destination so the completed image can replace it atomically.
work="$(mktemp -d "$(dirname "$output")/.desktop-dmg.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir "$work/volume"
ditto "$app" "$work/volume/Moltis Desktop.app"
ln -s /Applications "$work/volume/Applications"
# The Finder layout references this volume name and the two root item names.
# Copy it before creating the image so CI never needs a graphical Finder session.
art="$(dirname "$0")/../apps/desktop/installer"
cp "$art/background.png" "$work/volume/.background.png"
cp "$art/Finder.dsstore" "$work/volume/.DS_Store"
hdiutil create -srcfolder "$work/volume" -volname "Moltis Desktop" \
  -fs HFS+ -format UDZO "$work/desktop.dmg"

if [[ -n "${DESKTOP_SIGN_IDENTITY:-}" ]]; then
  codesign --sign "$DESKTOP_SIGN_IDENTITY" --timestamp --identifier org.moltis.desktop.dmg "$work/desktop.dmg"
fi
mv -f "$work/desktop.dmg" "$output"
echo "==> Built $output"
