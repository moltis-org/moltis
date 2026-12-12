#!/usr/bin/env bash
# Add the arm64 Virtualization.framework supervisor before sealing a local app.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
app="${1:?usage: package-desktop-vm-helper.sh APP}"
macos="$app/Contents/MacOS"
# Use the packaged architecture, including universal builds and cross-builds.
if ! lipo "$macos/moltis-desktop" -verify_arch arm64; then
  exit 0
fi
helper="$macos/moltis-virtual-mac"
xcrun swiftc -target arm64-apple-macos14 -O -warnings-as-errors \
  "$root"/apps/virtual-mac/*.swift -o "$helper"
sign_args=(--force --options runtime --sign "${DESKTOP_SIGN_IDENTITY:--}")
if [[ -n "${DESKTOP_SIGN_IDENTITY:-}" ]]; then
  sign_args+=(--timestamp)
fi
codesign "${sign_args[@]}" --entitlements "$root/apps/virtual-mac/helper.entitlements" "$helper"
