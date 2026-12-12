#!/bin/bash
# Run after preparing a signed probe, with the supervisor and capacity sources on the same base.
set -euo pipefail
umask 077
if [[ $# -ne 3 ]]; then
    echo "usage: bash test-handoff.sh BUNDLE PROBE_DIRECTORY SUPERVISOR_SOURCE_DIRECTORY" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d "$2/handoff.XXXXXX")
xcrun swiftc -j 1 -target arm64-apple-macos14 -emit-library -static -emit-module \
    -emit-module-path "$out/GuestCapacity.swiftmodule" -module-name GuestCapacity \
    "$here"/../Sources/GuestCapacity/*.swift -o "$out/libGuestCapacity.a"
xcrun swiftc -j 1 -target arm64-apple-macos14 -parse-as-library -I "$out" -L "$out" -lGuestCapacity \
    "$here/SessionHandoff.swift" "$3/GuestSession.swift" "$3/ControlSocket.swift" -o "$out/handoff"
codesign --force --sign - --options runtime --entitlements "$2/entitlements.plist" "$out/handoff"
MOLTIS_GUEST_SESSION=linux-offline MOLTIS_GUEST_DATA_DIR="$out" MOLTIS_GUEST_HEADROOM_MIB=16384 \
    "$out/handoff" "$out" "$1"
