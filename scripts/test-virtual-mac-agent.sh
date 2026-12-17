#!/bin/bash
# Check the exact payload without installing it, booting a guest or prompting for privacy access.
set -euo pipefail
[[ $# == 1 ]] || { echo "Usage: $0 IMAGE" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
agent="$root/apps/virtual-mac-agent"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/disk"
hdiutil attach -quiet -nobrowse -noautoopen -readonly -mountpoint "$work/disk" "$1"
trap 'hdiutil detach -quiet "$work/disk" && rm -rf "$work"' EXIT
pkgutil --expand-full "$work/disk/Install Moltis Guest Agent.pkg" "$work/pkg"
hdiutil detach -quiet "$work/disk"
trap 'rm -rf "$work"' EXIT
app="$work/pkg/Payload/Applications/Moltis Guest Agent.app"
plist="$work/pkg/Payload/Library/LaunchAgents/org.moltis.guest-agent.plist"
codesign --verify --strict --verbose "$app"
cmp "$app/Contents/Info.plist" "$agent/Info.plist"
cmp "$plist" "$agent/package/org.moltis.guest-agent.plist"
for script in preinstall postinstall; do
    cmp "$work/pkg/Scripts/$script" "$agent/package/$script"
    test -x "$work/pkg/Scripts/$script"
done
binary=$(plutil -extract ProgramArguments.0 raw "$plist")
test "$binary" = '/Applications/Moltis Guest Agent.app/Contents/MacOS/moltis-guest-agent'
test -x "$work/pkg/Payload$binary"
# Never execute the agent or any package script during this inspection.
mkdir -p "$work/Contents/MacOS" "$work/Contents/Resources"
cp "$1" "$work/Contents/Resources/MoltisGuestAgent.img"
probe="$work/Contents/MacOS/test"
xcrun swiftc -swift-version 6 -target arm64-apple-macos14.0 -parse-as-library \
    "$root/apps/virtual-mac/"{GuestInput,CLI/InstallerMedia}.swift "$agent"/{Actions,Transport,Tests}.swift -o "$probe"
codesign --force --sign - --entitlements "$root/apps/virtual-mac/helper.entitlements" "$probe"
"$probe"
