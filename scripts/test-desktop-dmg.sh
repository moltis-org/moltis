#!/usr/bin/env bash
# Exercise hdiutil, filesystem metadata and nested code signatures on macOS.
set -euo pipefail
scripts="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
app="$work/Moltis Desktop.app"
image="$work/Moltis disk image.dmg"
mkdir -p "$app/Contents/MacOS"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.moltis.test.desktop</string>
<key>CFBundleExecutable</key><string>moltis-desktop</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
printf 'int main(void) { return 0; }\n' | xcrun clang -x c - -o "$app/Contents/MacOS/moltis-desktop"
cp "$app/Contents/MacOS/moltis-desktop" "$app/Contents/MacOS/moltis"
codesign --force --sign - "$app/Contents/MacOS/moltis"
if DESKTOP_GUEST_MEDIA=1 DESKTOP_SIGN_IDENTITY=distribution "$scripts/package-desktop-vm-helper.sh" "$app"; then
  echo "accepted diagnostic media with a signing identity" >&2
  exit 1
fi
DESKTOP_SIGN_IDENTITY="" "$scripts/package-desktop-vm-helper.sh" "$app"
codesign --force --sign - "$app"
if [[ "$(uname -m)" == arm64 && "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ]]; then
  bash "$scripts/../apps/guest-capacity/Smoke/test-handoff.sh" --compile-only
  python3 "$scripts/../apps/virtual-mac/test_supervisor.py" "$app/Contents/MacOS/moltis-virtual-mac"
fi
DESKTOP_SIGN_IDENTITY='' "$scripts/package-desktop-dmg.sh" "$app" "$image"
"$scripts/verify-desktop-dmg.sh" "$image"

if [[ "${DESKTOP_GUEST_MEDIA:-0}" == 1 ]]; then
  if DESKTOP_GUEST_MEDIA=0 "$scripts/verify-desktop-dmg.sh" "$image"; then
    echo "accepted diagnostic media without explicit opt-in" >&2
    exit 1
  fi
  if DESKTOP_SIGN_IDENTITY=distribution "$scripts/package-desktop-dmg.sh" "$app" "$work/distribution.dmg"; then
    echo "accepted diagnostic media for distribution" >&2
    exit 1
  fi
fi

# A valid outer signature alone does not give the supervisor permission to use VZ.
helper="$app/Contents/MacOS/moltis-virtual-mac"
if [[ -f "$helper" ]]; then
  codesign --force --options runtime --sign - "$helper"
  codesign --force --sign - "$app"
  DESKTOP_SIGN_IDENTITY="" "$scripts/package-desktop-dmg.sh" "$app" "$work/no-entitlements.dmg"
  if "$scripts/verify-desktop-dmg.sh" "$work/no-entitlements.dmg"; then
    echo "accepted virtual Mac helper without virtualization entitlement" >&2
    exit 1
  fi
fi

printf x >> "$app/Contents/MacOS/moltis"
if "$scripts/package-desktop-dmg.sh" "$app" "$work/tampered.dmg"; then
  echo "unexpectedly packaged a daemon with a broken signature" >&2
  exit 1
fi

rm "$app/Contents/MacOS/moltis"
codesign --force --sign - "$app"
if "$scripts/package-desktop-dmg.sh" "$app" "$work/incomplete.dmg"; then
  echo "unexpectedly packaged an app without a daemon" >&2
  exit 1
fi

printf '#!/bin/sh\nexit 0\n' > "$app/Contents/MacOS/moltis"
chmod +x "$app/Contents/MacOS/moltis"
codesign --force --sign - "$app/Contents/MacOS/moltis"
codesign --force --sign - "$app"
if "$scripts/package-desktop-dmg.sh" "$app" "$work/launcher.dmg"; then
  echo "unexpectedly packaged a shell launcher as the daemon" >&2
  exit 1
fi
