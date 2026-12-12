#!/usr/bin/env bash
# Add the arm64 Virtualization.framework supervisor before sealing a local app.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
app="${1:?usage: package-desktop-vm-helper.sh APP}"
macos="$app/Contents/MacOS"
media="${DESKTOP_GUEST_MEDIA:-0}"
if [[ "$media" == 1 ]]; then
  if [[ -n "${DESKTOP_SIGN_IDENTITY:-}" || ! -x "$macos/moltis" ]]; then
    echo "Guest setup media is restricted to ad hoc All-in-One builds" >&2
    exit 1
  fi
  for script in build-virtual-mac-agent test-virtual-mac-agent; do
    if [[ ! -x "$root/scripts/$script.sh" ]]; then
      echo "Diagnostic media requires scripts/$script.sh" >&2
      exit 1
    fi
  done
fi
# Use the packaged architecture, including universal builds and cross-builds.
if ! lipo "$macos/moltis-desktop" -verify_arch arm64; then
  [[ "$media" != 1 ]] || { echo "Guest setup media requires arm64" >&2; exit 1; }
  exit 0
fi
helper="$macos/moltis-virtual-mac"
build_args=(-c release --arch arm64 --jobs 2 --package-path "$root/apps/virtual-mac")
swift build "${build_args[@]}" --product moltis-virtual-mac -Xswiftc -warnings-as-errors
bin_dir="$(swift build "${build_args[@]}" --show-bin-path)"
# Sign the copy inside the bundle, keeping SwiftPM's cached product reusable.
install -m 755 "$bin_dir/moltis-virtual-mac" "$helper"
sign_args=(--force --options runtime --sign "${DESKTOP_SIGN_IDENTITY:--}")
if [[ -n "${DESKTOP_SIGN_IDENTITY:-}" ]]; then
  sign_args+=(--timestamp)
fi
codesign "${sign_args[@]}" --entitlements "$root/apps/virtual-mac/helper.entitlements" "$helper"

if [[ "$media" == 1 ]]; then
  "$root/scripts/build-virtual-mac-agent.sh" "$app/Contents/Resources/MoltisGuestAgent.img"
fi
