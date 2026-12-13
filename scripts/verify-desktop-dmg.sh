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
app="$mount/Moltis.app"
[[ "$(diskutil info -plist "$mount" | plutil -extract VolumeName raw -)" == Moltis ]]
for key in CFBundleName CFBundleDisplayName; do
  [[ "$(plutil -extract "$key" raw "$app/Contents/Info.plist")" == Moltis ]]
done
[[ "$(readlink "$mount/Applications")" == /Applications ]]
art="$(dirname "$0")/../apps/desktop/installer"
cmp "$art/Finder.dsstore" "$mount/.DS_Store"
cmp "$art/background.png" "$mount/.background.png"
[[ -x "$app/Contents/MacOS/moltis-desktop" && -x "$app/Contents/MacOS/moltis" ]]
codesign --verify --strict --deep "$app"
if lipo "$app/Contents/MacOS/moltis-desktop" -verify_arch arm64; then
  helper="$app/Contents/MacOS/moltis-virtual-mac"
  [[ -x "$helper" ]]
  lipo "$helper" -verify_arch arm64
  codesign --verify --strict "$helper"
  codesign -d --verbose=2 "$helper" 2>&1 | grep -E '^CodeDirectory .*flags=[^ ]*[(,]runtime[,)]'
  codesign -d --entitlements - --xml "$helper" | python3 -c '
import plistlib, sys
data = sys.stdin.buffer.read()
entitlements = plistlib.loads(data) if data else {}
if entitlements.keys() != {"com.apple.security.virtualization"} or entitlements["com.apple.security.virtualization"] is not True:
    sys.exit(f"Unexpected virtual Mac helper entitlements: {entitlements!r}")
'
fi
media="$app/Contents/Resources/MoltisGuestAgent.img"
if [[ "${DESKTOP_GUEST_MEDIA:-0}" == 1 && -z "$gatekeeper" ]]; then
  [[ -f "$media" && ! -L "$media" ]]
  "$(dirname "$0")/test-virtual-mac-agent.sh" "$media"
elif [[ -e "$media" || -L "$media" ]]; then
  echo "Unexpected diagnostic guest media in desktop image" >&2
  exit 1
fi
if [[ "$gatekeeper" == --gatekeeper ]]; then
  xcrun stapler validate "$app"
  spctl --assess --type execute --verbose "$app"
fi
