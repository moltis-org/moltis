#!/bin/bash
# Run after preparing a signed probe, with the supervisor and capacity sources on the same base.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# -eq 1 && $1 == --compile-only ]]; then
    supervisor="$here/../../virtual-mac"
    out=$(mktemp -d)
    trap 'rm -rf "$out"' EXIT
elif [[ $# -eq 3 ]]; then
    supervisor=$3
    out=$(mktemp -d "$2/handoff.XXXXXX")
else
    echo "usage: bash test-handoff.sh --compile-only | BUNDLE PROBE_DIRECTORY SUPERVISOR_SOURCE_DIRECTORY" >&2
    exit 2
fi
xcrun swiftc -j 1 -target arm64-apple-macos14 -emit-library -static -emit-module \
    -emit-module-path "$out/GuestCapacity.swiftmodule" -module-name GuestCapacity \
    "$here"/../Sources/GuestCapacity/*.swift -o "$out/libGuestCapacity.a"
xcrun swiftc -j 1 -target arm64-apple-macos14 -parse-as-library -I "$out" -L "$out" -lGuestCapacity \
    "$here/SessionHandoff.swift" "$supervisor/GuestSession.swift" "$supervisor/ControlSocket.swift" \
    "$supervisor/GuestInput.swift" "$supervisor/GuestOperation.swift" \
    "$supervisor/Prerequisites.swift" "$supervisor/Guest.swift" -o "$out/handoff"
if [[ $# -eq 1 ]]; then
    exit 0
fi
codesign --force --sign - --options runtime --entitlements "$2/entitlements.plist" "$out/handoff"
MOLTIS_GUEST_SESSION=linux-offline MOLTIS_GUEST_DATA_DIR="$out" MOLTIS_GUEST_HEADROOM_MIB=16384 \
    "$out/handoff" "$out" "$1"
