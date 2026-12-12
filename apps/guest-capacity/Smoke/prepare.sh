#!/bin/bash
# Build the probe and validate the supplied EFI bundle without starting a VM.
set -euo pipefail
umask 077
if [[ $# -ne 3 ]]; then
    echo "usage: bash prepare.sh BUNDLE LEASE_DIRECTORY NEW_PROBE_DIRECTORY" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
out=$3
mkdir -m 700 "$out"
mkdir "$out/seed"
cp "$here/user-data" "$out/seed/user-data"
echo "instance-id: moltis-$(uuidgen)" > "$out/seed/meta-data"
hdiutil makehybrid -iso -joliet -default-volume-name cidata -o "$out/seed.iso" "$out/seed"
xcrun swiftc -j 1 -parse-as-library -target arm64-apple-macos13 \
    "$here"/../Sources/GuestCapacity/*.swift "$here/Probe.swift" -o "$out/probe"
plutil -create xml1 "$out/entitlements.plist"
/usr/libexec/PlistBuddy -c 'Add :com.apple.security.virtualization bool true' "$out/entitlements.plist"
codesign --force --sign - --options runtime --entitlements "$out/entitlements.plist" "$out/probe"
codesign --verify --strict "$out/probe"
"$out/probe" check "$1" "$2" "$out/seed.iso"
