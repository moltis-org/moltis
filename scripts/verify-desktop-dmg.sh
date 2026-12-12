#!/usr/bin/env bash
# Verify the final bytes, including Apple's distribution checks when requested.
set -euo pipefail

image="${1:?usage: verify-desktop-dmg.sh IMAGE [--gatekeeper]}"
gatekeeper="${2:-}"
if [[ -n "$gatekeeper" && "$gatekeeper" != --gatekeeper ]]; then
  echo "unknown option: $gatekeeper" >&2
  exit 2
fi

hdiutil verify "$image"
if [[ "$gatekeeper" == --gatekeeper ]]; then
  codesign --verify --strict "$image"
  xcrun stapler validate "$image"
  spctl --assess --type open --context context:primary-signature --verbose "$image"
fi

mount="$(mktemp -d)"
trap 'rmdir "$mount"' EXIT
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$image"
trap 'hdiutil detach "$mount" && rmdir "$mount" || exit 1' EXIT
app="$mount/Moltis Desktop.app"
[[ "$(readlink "$mount/Applications")" == /Applications ]]
[[ -x "$app/Contents/MacOS/moltis-desktop" && -x "$app/Contents/MacOS/moltis" ]]
codesign --verify --strict --deep "$app"
if [[ "$gatekeeper" == --gatekeeper ]]; then
  xcrun stapler validate "$app"
  spctl --assess --type execute --verbose "$app"
fi
