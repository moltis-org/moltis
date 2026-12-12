"""Exercise the Android UI on a dedicated, disposable emulator with two real TLS gateways."""

import argparse
import base64
import json
import os
import re
import secrets
import select
import shlex
import shutil
import socket
import ssl
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET
from contextlib import ExitStack
from datetime import UTC, datetime, timedelta
from pathlib import Path
from urllib.error import URLError
from urllib.request import Request, urlopen

PACKAGE = "org.moltis.android"
ALERT = "A command needs your approval"
NOTIFY = "Notify about replies and approvals while connected"
INVITATION = "Preview pairing invitation"
PASTE = "Paste a Moltis invitation"
NOTICE = "Preview only. Relay enrollment is unavailable in this build."


def prepare(root, gradle):
    """Trust only the ephemeral test certificate in a temporary copy of the debug app."""
    root.mkdir(mode=0o700)
    subprocess.run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-keyout",
            root / "key.pem",
            "-out",
            root / "cert.pem",
        ],
        check=True,
        stderr=subprocess.DEVNULL,
    )
    project = root / "app"
    android = Path(__file__).resolve().parents[1]
    shutil.copytree(android / "src", project / "src")
    for name in ("build.gradle", "settings.gradle"):
        shutil.copy(android / name, project)
    debug = project / "src/debug"
    (debug / "res/xml").mkdir(parents=True)
    (debug / "res/raw").mkdir()
    shutil.copy(root / "cert.pem", debug / "res/raw/test_gateway.pem")
    (debug / "AndroidManifest.xml").write_text(
        '<manifest xmlns:android="http://schemas.android.com/apk/res/android">'
        '<application android:networkSecurityConfig="@xml/test_gateway"/></manifest>'
    )
    (debug / "res/xml/test_gateway.xml").write_text(
        '<network-security-config><base-config cleartextTrafficPermitted="false">'
        '<trust-anchors><certificates src="@raw/test_gateway"/></trust-anchors>'
        "</base-config></network-security-config>"
    )
    subprocess.run(
        [
            gradle,
            "-p",
            project,
            "--offline",
            "--max-workers=2",
            "--no-daemon",
            "-Dorg.gradle.jvmargs=-Xmx768m",
            "assembleDebug",
        ],
        check=True,
        timeout=120,
    )


class Gateway:
    def __init__(self, root, tls, name, resources):
        self.seed = name + " transcript"
        self.context = ssl.create_default_context(cafile=str(tls / "cert.pem"))
        self.home = root / name
        sessions = self.home / "data/sessions"
        sessions.mkdir(parents=True)
        (sessions / "main.jsonl").write_text(json.dumps({"role": "user", "content": self.seed}) + "\n")
        config = self.home / "config"
        config.mkdir()
        (config / "moltis.toml").write_text(
            f"[tls]\nenabled = true\ncert_path = {json.dumps(str(tls / 'cert.pem'))}\n"
            f"key_path = {json.dumps(str(tls / 'key.pem'))}\n"
            '[tools.exec]\napproval_mode = "always"\n[tools.exec.sandbox]\nmode = "off"\n'
        )
        self.env = {
            "HOME": str(self.home),
            "PATH": os.environ["PATH"],
            "MOLTIS_PASSWORD": secrets.token_urlsafe(32),
        }
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            self.port = str(sock.getsockname()[1])
        self.origin = "https://127.0.0.1:" + self.port
        self.command = ["moltis", "--config-dir", config, "--data-dir", self.home / "data"]
        self.log = resources.enter_context((self.home / "gateway.log").open("w"))
        resources.callback(self.stop)
        self.start()
        self.admin, _ = self.issue("operator.admin")
        self.token, self.key_id = self.issue("operator.read,operator.write,operator.approvals")
        self.rpc("sessions.switch", {"key": "main"})

    def issue(self, scopes):
        created = subprocess.run(
            self.command + ["auth", "create-api-key", "--label", "AVD test", "--scopes", scopes],
            env=self.env,
            cwd=self.home,
            check=True,
            capture_output=True,
            text=True,
            timeout=15,
        )
        return re.search(r"^\s*(mk_[\w-]+)\s*$", created.stdout, re.MULTILINE)[1], re.search(
            r"ID:\s*(\d+)", created.stdout
        )[1]

    def start(self):
        self.process = subprocess.Popen(
            self.command + ["--bind", "127.0.0.1", "--port", self.port, "gateway"],
            env=self.env,
            cwd=self.home,
            stdout=self.log,
            stderr=self.log,
        )
        deadline = time.monotonic() + 15
        while self.process.poll() is None and time.monotonic() < deadline:
            try:
                with urlopen(self.origin + "/health", context=self.context, timeout=2):
                    return
            except URLError:
                time.sleep(0.2)
        raise RuntimeError("Isolated TLS gateway failed to start")

    def stop(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)

    def request(self, path, body=None, method="POST"):
        req = Request(
            self.origin + path,
            method=method,
            data=json.dumps(body).encode() if body else None,
            headers={"Authorization": "Bearer " + self.admin, "Content-Type": "application/json"},
        )
        with urlopen(req, context=self.context, timeout=10) as response:
            result = json.load(response)
        if not result.get("ok"):
            raise AssertionError("Fixture gateway rejected " + path)
        return result.get("payload")

    def rpc(self, method, params):
        return self.request("/api/rpc", {"method": method, "params": params})

    def revoke(self):
        self.request("/api/auth/api-keys/" + self.key_id, method="DELETE")

    def grants(self):
        req = Request(self.origin + "/api/auth/api-keys", headers={"Authorization": "Bearer " + self.admin})
        with urlopen(req, context=self.context, timeout=10) as response:
            keys = json.load(response)["api_keys"]
        scopes = {key["id"]: key["scopes"] for key in keys}
        return scopes, self.rpc("device.pair.list", {}), self.rpc("node.pair.list", {})


class Device:
    def __init__(self, serial):
        if not re.fullmatch(r"emulator-\d+", serial):
            raise ValueError("Use the serial of a dedicated Android emulator")
        self.serial = serial
        if not self.adb("emu", "avd", "name").startswith("moltis-qa-"):
            raise ValueError("Use a disposable AVD named moltis-qa-*")
        if self.shell("pm list packages " + PACKAGE):
            raise ValueError("Refusing to replace an installed Moltis app")

    def adb(self, *args, stdin=None):
        return subprocess.run(
            ["adb", "-s", self.serial, *args],
            check=True,
            timeout=20,
            input=stdin,
            text=True,
            capture_output=True,
        ).stdout.strip()

    def shell(self, command):
        return self.adb("shell", command)

    def connect(self, port, resources):
        port = "tcp:" + port
        self.adb("reverse", "--no-rebind", port, port)
        resources.callback(self.adb, "reverse", "--remove", port)

    def start(self):
        self.shell("am start -W -n " + PACKAGE + "/.SessionsActivity")

    def exit_preserving_alert(self):
        # Force-stop cancels notifications. Terminate only the disposable app's own
        # process after the launcher appears, and verify it exited before tapping.
        self.shell("am start -W -a android.intent.action.MAIN -c android.intent.category.HOME")
        pid = self.shell("pidof " + PACKAGE)
        if not pid.isdecimal():
            raise AssertionError("Expected one running Android test app")
        self.shell(f"run-as {PACKAGE} /system/bin/kill -9 {pid}")
        deadline = time.monotonic() + 5
        while self.shell("pidof " + PACKAGE + " || true"):
            if time.monotonic() >= deadline:
                raise AssertionError("Expected a cold start from the notification")
            time.sleep(0.1)

    def expect_alert(self, present):
        deadline = time.monotonic() + 6
        while time.monotonic() < deadline:
            if ("|" + PACKAGE + "|" in self.shell("cmd notification list")) == present:
                return
            time.sleep(0.2)
        raise AssertionError("Unexpected Android notification state")

    def screen(self, label, timeout=15, *, enabled=None, contains=False, rotation=None):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            dump = self.adb("exec-out", "uiautomator", "dump", "/dev/tty")
            if "</hierarchy>" not in dump:
                continue
            tree = ET.fromstring(dump[: dump.index("</hierarchy>") + len("</hierarchy>")])
            if rotation is not None and tree.get("rotation") != str(rotation):
                continue
            for view in tree.iter("node"):
                text = view.get("text", "").casefold().replace("’", "'")
                matches = label.casefold() in text if contains else label.casefold() == text
                if matches and (enabled is None or (view.get("enabled") == "true") == enabled):
                    return tree, view
        raise AssertionError("Timed out waiting for " + label)

    def wait(self, label, timeout=15, *, enabled=None, contains=False):
        return self.screen(label, timeout, enabled=enabled, contains=contains)[1]

    def tap(self, label):
        self.tap_node(self.wait(label, enabled=True))

    def tap_node(self, node):
        x1, y1, x2, y2 = map(int, re.findall(r"\d+", node.get("bounds")))
        self.shell(f"input tap {(x1 + x2) // 2} {(y1 + y2) // 2}")

    def type(self, value):
        # Keep ephemeral credentials out of host arguments, logs and exceptions.
        self.adb("shell", "-T", "sh", stdin="input text " + shlex.quote(value.replace(" ", "%s")) + "\n")

    def save(self, gateway):
        self.tap("https://moltis.example.com")
        self.type(gateway.origin)
        self.tap("Server API key")
        self.type(gateway.token)
        self.tap("Save and connect")
        self.wait("main")

    def conversation(self, gateway):
        tree, _ = self.screen("Send", enabled=True)
        labels = [node.get("text", "") for node in tree.iter("node")]
        if gateway.origin not in labels or not any(gateway.seed in label for label in labels):
            raise AssertionError("Ready conversation did not match its server and transcript")

    def rotate_draft(self, gateway):
        previous = self.shell("wm user-rotation")
        if not re.fullmatch(r"free|lock [0-3]", previous):
            raise AssertionError("Cannot restore the emulator's rotation setting")
        draft = "unsent-" + secrets.token_hex(8)
        self.tap("Message")
        self.type(draft)
        tree, _ = self.screen(draft)
        initial = int(tree.get("rotation"))
        try:
            for rotation in ((initial + 1) % 4, initial):
                self.shell(f"wm user-rotation lock {rotation}")
                self.screen(draft, rotation=rotation)
        finally:
            self.shell("wm user-rotation " + previous)
        self.conversation(gateway)
        print("Unsent draft survived rotation and returned to its owning server.", flush=True)

    def profile(self):
        files = self.shell(f"run-as {PACKAGE} ls shared_prefs").splitlines()
        if not {"servers.xml", "credentials.xml", "navigation.xml"}.issubset(files):
            raise AssertionError("Missing saved server state")
        prefs = " ".join(shlex.quote("shared_prefs/" + name) for name in sorted(files))
        if "android.permission.POST_NOTIFICATIONS: granted=false" not in self.shell(
            "dumpsys package " + PACKAGE
        ):
            raise AssertionError("Expected notification permission to remain denied")
        hashes = self.shell(f"run-as {PACKAGE} sha256sum {prefs}")
        if len(re.findall(r"^[0-9a-f]{64} ", hashes, re.MULTILINE)) != len(files):
            raise AssertionError("Could not verify saved server state")
        return hashes


def invitation(relay, *, expired=False, invalid=False):
    def encode(data):
        return base64.urlsafe_b64encode(data).decode("ascii").rstrip("=")

    pin = secrets.token_bytes(32)
    expiry = datetime.now(UTC) + timedelta(minutes=-2 if expired else 2)
    data = {
        "v": 1,
        "relays": [relay],
        "route": secrets.token_urlsafe(32),
        "secret": secrets.token_urlsafe(32),
        "hostX25519": secrets.token_urlsafe(32),
        "hostFingerprint": encode(pin),
        "expiresAt": expiry.strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    if invalid:
        data["token"] = secrets.token_urlsafe(32)
    value = "moltis-pair:" + encode(json.dumps(data, separators=(",", ":")).encode())
    details = (
        f"Host fingerprint from invitation\n{pin.hex(' ', 4)}\n\nRelays\n{relay}"
        f"\n\nExpires at {data['expiresAt']}"
    )
    return value, details


def check_dialog(tree, expected):
    # Never include the accessibility dump or invitation data in failures.
    nodes = list(tree.iter("node"))
    labels = {node.get("text", "") for node in nodes}
    if NOTICE not in labels or expected not in labels:
        raise AssertionError("Missing preview-only notice or incorrect invitation details")
    allowed = {"Pairing invitation", NOTICE, expected, PASTE, "Close", "Preview", ""}
    if not {label.casefold() for label in labels} <= {label.casefold() for label in allowed}:
        raise AssertionError("Unexpected text in pairing dialog")
    return [node for node in nodes if node.get("class") == "android.widget.EditText"]


def masked_action(device, label, length):
    # The dialog action is enabled even while Android is processing input.
    # Wait for every character, including the briefly echoed last one, to be masked.
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        tree, action = device.screen(label, enabled=True)
        fields = [node for node in tree.iter("node") if node.get("class") == "android.widget.EditText"]
        if len(fields) != 1 or fields[0].get("password") != "true":
            raise AssertionError("Invitation input is not a password field")
        text = fields[0].get("text", "")
        if not re.fullmatch(r"•*[A-Za-z0-9_-]?", text) or "moltis-pair:" in ET.tostring(tree, "unicode"):
            raise AssertionError("Invitation visible in accessibility tree")
        if text == "•" * length:
            return action
    raise AssertionError(f"Masked input has {len(text)} of {length} characters")


def check_invitation(device, relay, *, expired=False, invalid=False, cancel=False):
    value, details = invitation(relay, expired=expired, invalid=invalid)
    device.tap(PASTE)
    # A single long input command can lose key events on a two-core emulator.
    for offset in range(0, len(value), 64):
        device.type(value[offset : offset + 64])
    device.tap_node(masked_action(device, "Close" if cancel else "Preview", len(value)))
    if cancel:
        return
    error = None
    if invalid:
        error = "Invalid pairing invitation."
    elif expired:
        error = "Invitation expired. Create a new one on the host."
    tree, _ = device.screen(error or "Host fingerprint from invitation", contains=True)
    fields = check_dialog(tree, error or details)
    if error:
        if len(fields) != 1 or fields[0].get("text") != PASTE:
            raise AssertionError("Rejected invitation was not cleared")
    elif fields or any(node.get("text", "").casefold() == "preview" for node in tree.iter("node")):
        raise AssertionError("Valid preview left input or submit action available")


def preview(device, first, second):
    device.tap("Switch server")
    device.wait(first.origin)
    before = device.profile(), first.grants(), second.grants()
    with socket.socket() as listener, ExitStack() as resources:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        port = str(listener.getsockname()[1])
        device.connect(port, resources)
        relay = "https://127.0.0.1:" + port
        device.tap(INVITATION)
        check_invitation(device, relay, cancel=True)
        device.tap(INVITATION)
        check_invitation(device, relay, invalid=True)
        check_invitation(device, relay, expired=True)
        check_invitation(device, relay)
        device.tap("Close")
        device.wait(first.origin)
        if before != (device.profile(), first.grants(), second.grants()):
            raise AssertionError("Preview changed saved state or gateway grants")
        if select.select([listener], [], [], 0)[0]:
            raise AssertionError("Preview contacted the advertised relay")
    device.expect_alert(False)
    print(
        "Passed masked cancel, invalid, expired and valid offline previews. Profiles and grants unchanged.",
        flush=True,
    )
    device.save(second)
    device.tap("Switch server")
    device.tap(first.origin)
    device.wait("main")


def exercise(device, first, second, *, preview_only):
    device.start()
    device.save(first)
    preview(device, first, second)
    if preview_only:
        device.tap("main")
        device.conversation(first)
        print("Returned to saved server with the correct transcript.", flush=True)
        return
    device.tap(NOTIFY)
    device.tap("Don't allow")
    if device.wait(NOTIFY).get("checked") != "false":
        raise AssertionError("Permission denial left notifications enabled")
    device.tap(NOTIFY)
    device.tap("Allow")
    device.tap("main")
    device.conversation(first)
    device.rotate_draft(first)
    device.shell("am force-stop " + PACKAGE)
    device.start()
    device.conversation(first)
    print("Passed permission denial, opt-in, saved server and session after process restart.", flush=True)

    first.stop()
    device.wait("reconnecting", contains=True)
    device.wait("Send", enabled=False)
    first.start()
    device.conversation(first)
    print("Gateway restart disabled Send and restored the selected transcript.", flush=True)

    device.tap("Message")
    device.type("/sh printf android-alert")
    device.tap("Send")
    device.wait("Allow once")
    device.expect_alert(True)
    device.tap("All sessions")
    device.tap("Switch server")
    device.tap(second.origin)
    device.wait("main")
    if device.wait(NOTIFY).get("checked") != "false":
        raise AssertionError("Opt-in crossed the server boundary")
    device.tap("main")
    device.conversation(second)
    device.exit_preserving_alert()
    device.expect_alert(True)
    device.shell("cmd statusbar expand-notifications")
    device.tap(ALERT)
    device.conversation(first)
    device.tap("Deny")
    print("Cold notification opened the owning server and recovered its pending approval.", flush=True)
    deadline = time.monotonic() + 10
    while first.rpc("exec.approval.request", {"sessionKey": "main"})["requests"]:
        if time.monotonic() >= deadline:
            raise AssertionError("Approval remained pending after Deny")
        time.sleep(0.1)
    # A second client can resolve an approval while this screen is still open.
    first.rpc("chat.send", {"sessionKey": "main", "text": "/sh printf second-alert"})
    device.wait("Allow once")
    device.expect_alert(True)
    requests = first.rpc("exec.approval.request", {"sessionKey": "main"})["requests"]
    if len(requests) != 1 or requests[0]["command"] != "printf second-alert":
        raise AssertionError("Expected a single second approval")
    first.rpc("exec.approval.resolve", {"requestId": requests[0]["id"], "decision": "denied"})
    device.expect_alert(False)
    print("Remote denial cancelled the pending Android alert.", flush=True)
    first.revoke()
    device.wait("Enter a new API key", timeout=35, contains=True)
    device.expect_alert(False)
    device.tap(second.origin)
    device.tap("main")
    device.conversation(second)
    print("Revocation cleared the affected credential and preserved the other server.", flush=True)


def run(root, serial, *, preview_only):
    device = Device(serial)
    with tempfile.TemporaryDirectory() as temp, ExitStack() as resources:
        first = Gateway(Path(temp), root, "Alpha", resources)
        second = Gateway(Path(temp), root, "Beta", resources)
        device.connect(first.port, resources)
        device.connect(second.port, resources)
        device.adb("install", root / "app/build/outputs/apk/debug/MoltisAndroid-debug.apk")
        resources.callback(device.adb, "uninstall", PACKAGE)
        exercise(device, first, second, preview_only=preview_only)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--prepare", metavar="GRADLE")
    mode.add_argument("--serial")
    parser.add_argument(
        "--preview-only", action="store_true", help="Stop after checking the original transcript"
    )
    args = parser.parse_args()
    if args.preview_only and not args.serial:
        parser.error("--preview-only requires --serial")
    if args.prepare:
        prepare(args.directory.resolve(), args.prepare)
    else:
        run(args.directory.resolve(), args.serial, preview_only=args.preview_only)
