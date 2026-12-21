#!/bin/sh
# Archives Moltis for iOS and uploads it to TestFlight with an App Store
# Connect API key: Xcode signs automatically with the key (no certificates
# or profiles in the repository) and uploads the export itself.
#
# Needs: APPLE_TEAM_ID, ASC_KEY_ID, ASC_ISSUER_ID, and ASC_KEY_P8 (the .p8
# file's contents). In CI it also needs IOS_SIGNING_P12_BASE64 and
# IOS_SIGNING_P12_PASSWORD, the certificate the archive signs with
# (tools/signing.sh says why). Distribution needs no certificate here: the
# export signs with the team's cloud-managed one. BUILD_NUMBER defaults to
# the UTC timestamp YYYYMMDDHHMM, or one more than the highest build App
# Store Connect already has if that is at or ahead of the clock
# (next-build.py). The build's "What to Test" lists the commits since the
# last build (testflight_notes.py), so this needs the checkout's full
# history. Without the key it says so and exits 0, so CI passes before the
# secrets exist.
set -eu
export PYTHONDONTWRITEBYTECODE=1
cd "$(dirname "$0")/.."

if [ -z "${ASC_KEY_P8:-}" ] || [ -z "${ASC_KEY_ID:-}" ] || [ -z "${ASC_ISSUER_ID:-}" ] || [ -z "${APPLE_TEAM_ID:-}" ]; then
    echo "TestFlight upload skipped: set APPLE_TEAM_ID, ASC_KEY_ID, ASC_ISSUER_ID, and ASC_KEY_P8."
    exit 0
fi

xcodebuild_cmd=${XCODEBUILD:-xcodebuild}
retry_attempts=${APPLE_RETRY_ATTEMPTS:-3}
retry_delay=${APPLE_RETRY_DELAY:-30}
case "$retry_attempts" in
    ''|*[!0-9]*) echo "APPLE_RETRY_ATTEMPTS must be a positive integer." >&2; exit 1 ;;
esac
if [ "$retry_attempts" -lt 1 ]; then
    echo "APPLE_RETRY_ATTEMPTS must be a positive integer." >&2
    exit 1
fi
case "$retry_delay" in
    ''|*[!0-9]*) echo "APPLE_RETRY_DELAY must be whole seconds." >&2; exit 1 ;;
esac

# shellcheck source=apps/ios/tools/signing.sh
. tools/signing.sh
tmp_root=${TMPDIR:-/tmp}
work=$(mktemp -d "${tmp_root%/}/moltis-testflight.XXXXXX")
cleaned=0
cleanup() {
    if [ "$cleaned" -eq 1 ]; then
        return 0
    fi
    cleaned=1
    signing_cleanup
    rm -rf "$work"
}
on_int() {
    cleanup
    trap - INT
    exit 130
}
on_term() {
    cleanup
    trap - TERM
    exit 143
}
trap cleanup EXIT
trap on_int INT
trap on_term TERM
key="$work/AuthKey.p8"
umask 077
printf '%s\n' "$ASC_KEY_P8" > "$key"
signing_setup "$work"
bundle_id=org.moltis.ios
if [ -z "${BUILD_NUMBER:-}" ]; then
    echo "Asking App Store Connect for the last build number…"
    BUILD_NUMBER=$(python3 tools/next-build.py "$bundle_id")
fi
build=$BUILD_NUMBER
# Before the archive, so a problem here costs seconds, not an upload.
echo "Writing the notes from the commits since the last build…"
python3 tools/testflight_notes.py compose "$bundle_id" > "$work/notes.txt"
cat "$work/notes.txt"

cat > "$work/ExportOptions.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>method</key><string>app-store-connect</string>
<key>destination</key><string>upload</string>
<key>teamID</key><string>$APPLE_TEAM_ID</string>
<key>signingStyle</key><string>automatic</string>
<key>manageAppVersionAndBuildNumber</key><false/>
</dict></plist>
PLIST

# Apple's provisioning and upload services drop connections now and then
# ("The network connection was lost"). Retry archive and export/upload so a
# transient drop does not fail the whole TestFlight job.
retry_step() {
    label=$1
    clean_path=$2
    shift 2
    attempt=1
    while [ "$attempt" -le "$retry_attempts" ]; do
        rm -rf "$clean_path"
        if "$@"; then
            return 0
        fi
        if [ "$attempt" -ge "$retry_attempts" ]; then
            return 1
        fi
        echo "$label failed (attempt $attempt of $retry_attempts); retrying in ${retry_delay}s…" >&2
        sleep "$retry_delay"
        attempt=$((attempt + 1))
    done
}

run_archive() {
    "$xcodebuild_cmd" archive -project Moltis.xcodeproj -scheme Moltis \
        -configuration Release \
        -destination 'generic/platform=iOS' -archivePath "$work/Moltis.xcarchive" \
        DEVELOPMENT_TEAM="$APPLE_TEAM_ID" CURRENT_PROJECT_VERSION="$build" \
        -allowProvisioningUpdates \
        -authenticationKeyPath "$key" \
        -authenticationKeyID "$ASC_KEY_ID" \
        -authenticationKeyIssuerID "$ASC_ISSUER_ID" \
        -quiet
}

run_export() {
    # The export copies with /usr/bin/rsync, which starts its other end as the
    # first `rsync` on PATH; Homebrew's rejects the options Apple's passes
    # ("--extended-attributes: unknown option"), so the system PATH only.
    PATH=/usr/bin:/bin:/usr/sbin:/sbin "$xcodebuild_cmd" -exportArchive \
        -archivePath "$work/Moltis.xcarchive" \
        -exportOptionsPlist "$work/ExportOptions.plist" -exportPath "$work/export" \
        -allowProvisioningUpdates \
        -authenticationKeyPath "$key" \
        -authenticationKeyID "$ASC_KEY_ID" \
        -authenticationKeyIssuerID "$ASC_ISSUER_ID" \
        -quiet
}

if [ ! -f local.xcconfig ]; then
    printf '// Auto-generated stub for CI/TestFlight builds.\nDEVELOPMENT_TEAM =\n' > local.xcconfig
fi
echo "Generating the Xcode project…"
xcodegen -q
echo "Archiving Moltis, build $build (several minutes; xcodebuild prints only errors)…"
retry_step "xcodebuild archive" "$work/Moltis.xcarchive" run_archive
# The export re-signs with the distribution profile and uploads to App Store Connect.
echo "Archived. Signing for distribution and uploading to App Store Connect…"
retry_step "xcodebuild -exportArchive" "$work/export" run_export
echo "Uploaded build $build. Setting its notes once App Store Connect has it (up to 30 minutes)…"
python3 tools/testflight_notes.py publish "$bundle_id" "$build" "$work/notes.txt"
echo "Adding build $build to every external TestFlight group and submitting it for review…"
python3 tools/testflight_distribution.py "$bundle_id" "$build"
echo "Build $build has its notes, is in the external groups, and is submitted for Beta App Review."
