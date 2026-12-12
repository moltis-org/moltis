#!/bin/bash
# Diagnostic guest media. Never run the installer on the build host.
set -euo pipefail
[[ $# == 1 ]] || { echo "Usage: $0 OUTPUT.img" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
agent="$root/apps/virtual-mac-agent"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/root/Applications/Moltis Guest Agent.app"
agents="$work/root/Library/LaunchAgents"
mkdir -p "$app/Contents/MacOS" "$agents" "$work/scripts" "$work/media"
xcrun swiftc -O -swift-version 6 -target arm64-apple-macos14.0 \
    "$root/apps/virtual-mac/GuestInput.swift" "$agent"/{main,Actions,Transport}.swift \
    -o "$app/Contents/MacOS/moltis-guest-agent"
install -m 644 "$agent/Info.plist" "$app/Contents/"
install -m 644 "$agent/package/org.moltis.guest-agent.plist" "$agents/"
install -m 755 "$agent/package/"{preinstall,postinstall} "$work/scripts/"
plutil -lint "$app/Contents/Info.plist" "$agents/org.moltis.guest-agent.plist"
codesign --force --options runtime --sign - "$app"
codesign --verify --strict "$app"
pkgbuild --root "$work/root" --component-plist "$agent/package/components.plist" \
    --scripts "$work/scripts" --identifier org.moltis.guest-agent --version 0.1.0 \
    --ownership recommended --install-location / "$work/media/Install Moltis Guest Agent.pkg"
# UDTO gives Virtualization.framework raw sectors rather than a compressed DMG.
hdiutil create -quiet -srcfolder "$work/media" -volname 'Moltis Guest Agent' \
    -fs HFS+ -format UDTO "$work/disk"
mkdir -p "$(dirname "$1")"
mv "$work/disk.cdr" "$1"
