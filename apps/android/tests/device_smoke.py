"""Exercise the Android UI on a dedicated, disposable emulator with two real TLS gateways."""

import argparse
import json
import os
import re
import secrets
import shlex
import shutil
import socket
import ssl
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET
from contextlib import ExitStack
from pathlib import Path
from urllib.error import URLError
from urllib.request import Request, urlopen

PACKAGE = "org.moltis.android"
ALERT = "A command needs your approval"
NOTIFY = "Notify about replies and approvals while connected"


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

    def connect(self, gateway, resources):
        port = "tcp:" + gateway.port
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

    def wait(self, label, timeout=15, *, enabled=None, contains=False):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            dump = self.adb("exec-out", "uiautomator", "dump", "/dev/tty")
            if "</hierarchy>" not in dump:
                continue
            tree = ET.fromstring(dump[: dump.index("</hierarchy>") + len("</hierarchy>")])
            for view in tree.iter("node"):
                text = view.get("text", "").casefold().replace("’", "'")
                matches = label.casefold() in text if contains else label.casefold() == text
                if matches and (enabled is None or (view.get("enabled") == "true") == enabled):
                    return view
        raise AssertionError("Timed out waiting for " + label)

    def tap(self, label):
        node = self.wait(label, enabled=True)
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
        self.wait(gateway.origin)
        self.wait(gateway.seed, contains=True)
        self.wait("Send", enabled=True)


def exercise(device, first, second):
    device.start()
    device.save(first)
    device.tap(NOTIFY)
    device.tap("Don't allow")
    if device.wait(NOTIFY).get("checked") != "false":
        raise AssertionError("Permission denial left notifications enabled")
    device.tap(NOTIFY)
    device.tap("Allow")
    device.tap("main")
    device.conversation(first)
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
    device.save(second)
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


def run(root, serial):
    device = Device(serial)
    with tempfile.TemporaryDirectory() as temp, ExitStack() as resources:
        first = Gateway(Path(temp), root, "Alpha", resources)
        second = Gateway(Path(temp), root, "Beta", resources)
        device.connect(first, resources)
        device.connect(second, resources)
        device.adb("install", root / "app/build/outputs/apk/debug/MoltisAndroid-debug.apk")
        resources.callback(device.adb, "uninstall", PACKAGE)
        exercise(device, first, second)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--prepare", metavar="GRADLE")
    mode.add_argument("--serial")
    args = parser.parse_args()
    if args.prepare:
        prepare(args.directory.resolve(), args.prepare)
    else:
        run(args.directory.resolve(), args.serial)
