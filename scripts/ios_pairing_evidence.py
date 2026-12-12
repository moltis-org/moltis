"""Validate the packaged iOS pairing test inputs and publish only allowlisted evidence."""

import hashlib
import json
import os
import plistlib
import re
import subprocess
import tempfile
from contextlib import contextmanager
from pathlib import Path

TEST = "PairedRelayTests/testPackagedOrdinaryOperatorLifecycle"
RESTRICTED_TEST = "PairedRelayTests/testConfirmedGrantApprovalReconnectAndRevocation"
DAEMON = Path("Moltis Desktop.app/Contents/MacOS/moltis")
SFO = "sfo3.relay.sheprd.org"


def digest(path, label, expected=None):
    if not path.is_file():
        raise ValueError(f"Missing {label}")
    sha = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(chunk)
    actual = sha.hexdigest()
    if expected is not None and actual != expected.lower():
        raise ValueError(f"{label} SHA-256 mismatch")
    return actual


def verify_daemon(path, expected):
    if not os.access(path, os.X_OK) or path.is_symlink():
        raise ValueError("Expected an executable daemon file")
    return digest(path, "gateway", expected)


@contextmanager
def mounted_image(image):
    # A desktop QA run may already own this read-only volume. Never detach its mount.
    inventory = plistlib.loads(
        subprocess.check_output(["hdiutil", "info", "-plist"], stderr=subprocess.PIPE)
    )
    for entry in inventory["images"]:
        if entry.get("image-path") == str(image) and entry.get("writeable") is False:
            for volume in entry["system-entities"]:
                if "mount-point" in volume:
                    yield Path(volume["mount-point"])
                    return

    mount = Path(tempfile.mkdtemp(prefix="ios-dmg-"))
    try:
        subprocess.run(
            [
                "hdiutil",
                "attach",
                "-readonly",
                "-nobrowse",
                "-noautoopen",
                "-mountpoint",
                mount,
                image,
            ],
            check=True,
            capture_output=True,
        )
        try:
            yield mount
        finally:
            subprocess.run(
                ["hdiutil", "detach", mount], check=True, capture_output=True
            )
    finally:
        # Never recursively walk a volume if detach failed.
        if mount.exists() and not os.path.ismount(mount):
            mount.rmdir()


def verify_image(image, expected_image, expected_gateway):
    image_hash = digest(image, "DMG", expected_image)
    try:
        with mounted_image(image) as mount:
            gateway = mount / DAEMON
            if not gateway.resolve().is_relative_to(mount.resolve()):
                raise ValueError("Gateway outside the mounted app")
            verify_daemon(gateway, expected_gateway)
    except subprocess.CalledProcessError as error:
        raise ValueError(f"DMG {error.cmd[1]} failed") from None
    return image_hash


def pinned_launcher(checkout, revision, destination):
    if not re.fullmatch("[a-fA-F0-9]{7,40}", revision):
        raise ValueError("Expected a relay commit hash")
    git = ["git", "-C", checkout]
    commit = subprocess.check_output(
        [*git, "rev-parse", "--verify", revision + "^{commit}"],
        text=True,
        stderr=subprocess.PIPE,
    ).strip()
    # Use committed scripts even when the relay owner's checkout has advanced.
    for name in ("run.py", "lifecycle.py"):
        source = subprocess.check_output(
            [*git, "show", f"{commit}:scripts/relay-smoke/{name}"],
            stderr=subprocess.PIPE,
        )
        (destination / name).write_bytes(source)
    return commit


def gateway_client(udid, bundle, test):
    devices = json.loads(
        subprocess.check_output(["xcrun", "simctl", "list", "devices", "--json"])
    )["devices"]
    if not any(
        device["udid"] == udid and device["state"] == "Booted"
        for runtime, entries in devices.items()
        if ".iOS-" in runtime
        for device in entries
        if ".iPhone-" in device.get("deviceTypeIdentifier", "")
    ):
        raise ValueError("Expected a booted iPhone simulator")
    return [
        "xcodebuild",
        "-quiet",
        "-project",
        "apps/ios/Moltis.xcodeproj",
        "-scheme",
        "MoltisGateway",
        "-destination",
        "platform=iOS Simulator,id=" + udid,
        "-derivedDataPath",
        "apps/ios/.derivedData-local-validate",
        "-jobs",
        "2",
        "-disableAutomaticPackageResolution",
        "-skipPackageUpdates",
        "-parallel-testing-enabled",
        "NO",
        "-resultBundlePath",
        bundle,
        f"-only-testing:MoltisGatewayTests/{test}",
        "CODE_SIGN_IDENTITY=-",
        "DEVELOPMENT_TEAM=",
        "test",
    ]


def test_cases(nodes):
    for node in nodes:
        if node["nodeType"] == "Test Case":
            yield node
        yield from test_cases(node.get("children", []))


def simulator_evidence(results, udid, test=TEST):
    devices = results["devices"]
    if len(devices) != 1:
        raise ValueError("Expected one simulator result")
    device = devices[0]
    if (
        device["deviceId"] != udid
        or device["platform"] != "iOS Simulator"
        or not device["modelName"].startswith("iPhone")
    ):
        raise ValueError("Unexpected XCTest destination")
    cases = list(test_cases(results["testNodes"]))
    if (
        len(cases) != 1
        or cases[0]["nodeIdentifier"] != test + "()"
        or cases[0]["result"] != "Passed"
    ):
        raise ValueError("Expected exactly one passing native gateway test")
    return {key: device[key] for key in ("platform", "modelName", "osVersion")}


def verify_transport(hosted, diagnostics):
    lines = diagnostics.splitlines()
    if (
        hosted
        and f"Authenticated session through hosted relay https://{SFO}".encode()
        not in lines
    ):
        raise ValueError("Missing authenticated hosted session")
    # Proof v4 owned a second chat socket. In v5 the native client owns it.
    if not any(
        line in lines
        for line in (
            b"Live node closed, relay redial refused, node token and operator key rejected",
            b"Live node and chat sockets closed, relay redial refused, node token and operator key rejected",
        )
    ):
        raise ValueError("Missing relay revocation evidence")


def test_results(bundle):
    return json.loads(
        subprocess.check_output(
            ["xcrun", "xcresulttool", "get", "test-results", "tests", "--path", bundle],
            stderr=subprocess.PIPE,
        )
    )


def failure_locations(bundle):
    # Never emit assertion values, user text, tokens or raw provider errors.
    if not bundle.exists():
        return ""
    try:
        results = test_results(bundle)
    except (subprocess.CalledProcessError, ValueError):
        return ""
    locations = set()
    for case in test_cases(results.get("testNodes", [])):
        for child in case.get("children", []):
            if child["nodeType"] == "Failure Message":
                locations.update(
                    re.findall(
                        r"(?:PairedRelayTests|GatewayTests)\.swift:\d+", child["name"]
                    )
                )
    return " at " + ", ".join(sorted(locations)) if locations else ""


def acceptance(bundle, udid, hosted, diagnostics):
    return simulator_report(test_results(bundle), udid, hosted, diagnostics)


def restricted_report(results, udid, diagnostics):
    marker = (
        b"Scoped approval, gateway restart, grant revocation and denied redial passed"
    )
    if marker not in diagnostics.splitlines():
        raise ValueError("Missing restricted host and relay evidence")
    return {
        "result": "passed",
        "physical_cellular": "untested",
        "device": simulator_evidence(results, udid, RESTRICTED_TEST),
        "client": "Moltis iOS XCTest, Apollo GraphQL, WebSocket, URLSession",
        "transport": "Sheprd loopback test bridge, relay_grants native router",
        "enrollment": "fresh restricted grant, replay rejected",
        "approval": "host requested, iOS approved, manager confirmed, /sh forbidden",
        "transcript": "seeded session unchanged after restart, blocked draft and upload retained",
        "revocation": "live access revoked, manual retry disabled, stale grant refused",
    }


def simulator_report(results, udid, hosted, diagnostics):
    verify_transport(hosted, diagnostics)
    return {
        "result": "passed",
        "physical_cellular": "untested",
        "device": simulator_evidence(results, udid),
        "client": "Moltis iOS XCTest, Apollo GraphQL, WebSocket, URLSession",
        "transport": f"Sheprd encrypted test bridge over WSS to {SFO}"
        if hosted
        else "Sheprd loopback test bridge",
        "enrollment": "ordinary operator via test controller, replay rejected",
        "approval": "read/write/approvals only, allow once, stdout verified",
        "transcript": "same session, roles, text, run IDs and document after gateway restart",
        "revocation": "live socket closed, redial refused, node and operator credentials rejected",
    }
