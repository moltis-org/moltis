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
codesign --force --sign - "$app"
DESKTOP_SIGN_IDENTITY='' "$scripts/package-desktop-dmg.sh" "$app" "$image"
"$scripts/verify-desktop-dmg.sh" "$image"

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
