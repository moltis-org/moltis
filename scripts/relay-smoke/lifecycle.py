"""Host-side control of a disposable Moltis gateway for the local pairing proof."""

import base64
import contextlib
import datetime as dt
import http.server
import json
import os
import re
import secrets
import subprocess
import time
import urllib.request

UTC = dt.timezone.utc  # noqa: UP017 - support Python 3.10


def encode(raw):
    return base64.urlsafe_b64encode(bytes(raw)).decode().rstrip("=")


def decode(text):
    raw = base64.b64decode(text + "=" * (-len(text) % 4), altchars=b"-_", validate=True)
    if encode(raw) != text:
        raise ValueError("Noncanonical invitation field")
    return raw


def invitation(host):
    expires = dt.datetime.now(UTC) + dt.timedelta(seconds=host["seconds"])
    wire = {
        "v": 1,
        "relays": [host["relay"]],
        "route": host["route"],
        "hostX25519": encode(host["x"]),
        "hostFingerprint": encode(host["fingerprint"]),
        "secret": encode(host["secret"]),
        "expiresAt": expires.isoformat(timespec="milliseconds"),
    }
    return "moltis-pair:" + encode(json.dumps(wire, separators=(",", ":")).encode())


def scan(text, expected_relay):
    scheme, _, data = text.partition(":")
    wire = json.loads(decode(data))
    if scheme != "moltis-pair" or wire["v"] != 1 or wire["relays"] != [expected_relay]:
        raise ValueError("Expected a v1 invitation for the test relay")
    expires = dt.datetime.fromisoformat(wire["expiresAt"])
    if expires <= dt.datetime.now(UTC):
        raise TimeoutError("Invitation expired")
    fields = {}
    for field in ("hostX25519", "hostFingerprint", "secret", "route"):
        raw = decode(wire[field])
        if len(raw) != 32:
            raise ValueError("Wrong invitation field length")
        fields[field] = list(raw)
    return fields


def create_key(moltis, env, root, label, scopes):
    result = subprocess.run(
        [moltis, "auth", "create-api-key", "--label", label, "--scopes", scopes],
        capture_output=True,
        text=True,
        env=env,
        cwd=root,
        timeout=15,
        check=True,
    )
    key = re.search(r"\bmk_[A-Za-z0-9_-]+", result.stdout)
    if not key:
        raise RuntimeError("Moltis did not issue a test API key")
    return key.group()


class Gateway:
    def __init__(self, port, moltis, env, root):
        self.origin = f"http://127.0.0.1:{port}"
        self.key = create_key(moltis, env, root, "test-host", "operator.admin")

    def request(self, path, body=None, method="POST"):
        request = urllib.request.Request(
            self.origin + path,
            method=method,
            data=json.dumps(body).encode() if body is not None else None,
            headers={
                "Authorization": "Bearer " + self.key,
                "Content-Type": "application/json",
            },
        )
        with urllib.request.urlopen(request, timeout=10) as response:
            return json.load(response)

    def rpc(self, method, **params):
        result = self.request(
            "/api/rpc", {"id": "host", "method": method, "params": params}
        )
        if result.get("ok") is not True:
            raise RuntimeError(f"Host RPC failed: {method}")
        return result["payload"]

    def verify_active(self, device, expected):
        active = [d["deviceId"] for d in self.rpc("device.pair.list")]
        if active != ([device] if expected else []):
            raise RuntimeError("Unexpected active Moltis devices")


def seed_transcript(host, session):
    # A denied approval produces a real persisted turn without running a command
    # or requiring an inference server.
    command = "printf relay-" + secrets.token_hex(8)
    run = host.rpc("chat.send", sessionKey=session, text="/sh " + command)["runId"]
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        rows = host.rpc("exec.approval.request", sessionKey=session)["requests"]
        if len(rows) == 1 and rows[0]["command"] == command:
            host.rpc(
                "exec.approval.resolve", requestId=rows[0]["id"], decision="denied"
            )
            break
        time.sleep(0.05)
    else:
        raise RuntimeError("Missing test approval")
    while time.monotonic() < deadline:
        rows = host.rpc("chat.history", sessionKey=session)
        if any(
            row["role"] == "tool_result"
            and row.get("success") is False
            and row.get("run_id") == run
            for row in rows
        ):
            return
        time.sleep(0.05)
    raise RuntimeError("Missing persisted denial")


class ControlHandler(http.server.BaseHTTPRequestHandler):
    timeout = 5

    def log_message(self, *_args):
        pass

    def do_POST(self):
        if not secrets.compare_digest(
            self.headers.get("Authorization", "").encode(),
            ("Bearer " + self.server.token).encode(),
        ):
            self.send_error(401)
            return
        if self.path != self.server.expected:
            self.send_error(409)
            return
        size = 6 if self.path == "/confirm" else 0
        if self.headers.get("Content-Length", "0") != str(size):
            self.send_error(400)
            return
        if self.path == "/confirm":
            code = self.rfile.read(size)
            if len(code) != size or not code.isdigit():
                self.send_error(400)
                return
            result = self.server.advance(code)
            if result is None:
                self.send_error(403)
                raise RuntimeError("Native confirmation rejected")
        if self.path == "/invitation":
            result = self.server.advance()
        if self.path in ("/confirm", "/invitation"):
            body = json.dumps(result).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)
        else:
            self.server.advance()
            self.send_response(204)
            self.end_headers()
        self.server.expected = None


class Controls(http.server.HTTPServer):
    timeout = 0.25

    def __init__(self):
        super().__init__(("127.0.0.1", 0), ControlHandler)
        self.token = secrets.token_urlsafe(32)

    def handle_error(self, request, client_address):
        # Propagate fixture failures instead of leaving the client waiting.
        raise RuntimeError("Fixture control request failed")

    def wait_for(self, client, path, action):
        self.expected = path
        self.advance = action
        deadline = time.monotonic() + 90
        while self.expected:
            if client.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError(f"Client did not request {path}")
            self.handle_request()


def native_client(
    command, code, fingerprint, confirm, restart, revoke, *, hosted, approval_steps=()
):
    with Controls() as controls:
        env = dict(
            os.environ,
            TEST_RUNNER_MOLTIS_TEST_CONTROL_PORT=str(controls.server_port),
            TEST_RUNNER_MOLTIS_TEST_CONTROL_TOKEN=controls.token,
            TEST_RUNNER_MOLTIS_TEST_HOST_FINGERPRINT=fingerprint,
            TEST_RUNNER_MOLTIS_TEST_RELAY="scoped"
            if approval_steps
            else ("hosted" if hosted else "local"),
        )
        for field in ("PORT", "TOKEN", "SESSION", "PAIRING_CODE"):
            env.pop("TEST_RUNNER_MOLTIS_TEST_" + field, None)
        if code:
            env["TEST_RUNNER_MOLTIS_TEST_PAIRING_CODE"] = code
        else:
            grant = confirm(None)
            if grant is None:
                raise RuntimeError("Automatic confirmation expired")
            env.update(
                TEST_RUNNER_MOLTIS_TEST_PORT=str(grant["port"]),
                TEST_RUNNER_MOLTIS_TEST_TOKEN=grant["token"],
                TEST_RUNNER_MOLTIS_TEST_SESSION=grant["session"],
            )
        with subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL) as client:
            try:
                if code:
                    controls.wait_for(client, "/confirm", confirm)
                for operation, action in approval_steps:
                    controls.wait_for(client, operation, action)
                controls.wait_for(client, "/restart", restart)
                controls.wait_for(client, "/revoke", revoke)
                if client.wait(timeout=30):
                    raise RuntimeError("Native pairing client failed")
            finally:
                if client.poll() is None:
                    client.kill()


def exercise(probe, host, restart, client, confirm_on_client, hosted):
    # Only the fixture controller uses these pipes. Never log their contents.
    def receive(operation):
        line = probe.stdout.readline()
        if not line:
            raise RuntimeError(f"Probe stopped before {operation}")
        data = json.loads(line)
        if data["op"] != operation:
            raise RuntimeError(f"Expected {operation}")
        return data

    def reply(value):
        print(json.dumps(value), file=probe.stdin, flush=True)

    if hosted:
        relay = "https://sfo3.relay.sheprd.org"
        fresh = receive("fresh")
    else:
        short = receive("short")
        relay = short["relay"]
        expired = invitation(short)
        reply(scan(expired, relay))
        fresh = receive("fresh")
        try:
            scan(expired, relay)
        except TimeoutError:
            print("Expired invitation rejected by relay and scanner", flush=True)
        else:
            raise RuntimeError("Client accepted an expired invitation")
    deadline = time.monotonic() + fresh["seconds"]
    reply(scan(invitation(fresh), relay))

    request = receive("request")
    device = encode(request["peer"])
    pending = host.rpc(
        "node.pair.request", deviceId=device, displayName="Relay proof", platform="ios"
    )
    requests = host.rpc("node.pair.list")
    if [(r["id"], r["deviceId"]) for r in requests] != [(pending["id"], device)]:
        raise RuntimeError("Authenticated tunnel peer missing from pending devices")
    host.verify_active(device, False)
    key_id = None

    def confirm(code):
        nonlocal key_id
        if time.monotonic() >= deadline or (
            confirm_on_client
            and not secrets.compare_digest(code, request["hostCode"].encode())
        ):
            host.rpc("device.pair.reject", id=pending["id"])
            host.verify_active(device, False)
            if host.rpc("node.pair.list"):
                raise RuntimeError("Rejected request still pending")
            if not client:
                raise RuntimeError("Pairing expired before confirmation")
            return None
        reply({})
        receive("confirmed")
        approved = host.rpc("device.pair.approve", id=pending["id"])
        host.verify_active(device, True)
        if host.rpc("node.pair.list"):
            raise RuntimeError("Approved request still pending")
        scopes = ["operator.read", "operator.write"]
        if confirm_on_client:
            scopes.append("operator.approvals")
        key = host.request("/api/auth/api-keys", {"label": device, "scopes": scopes})
        key_id = key["id"]
        session = "session:" + secrets.token_hex(16)
        host.rpc("sessions.switch", key=session)
        if client:
            seed_transcript(host, session)
        reply(
            {
                "device": device,
                "token": approved["deviceToken"],
                "bearer": key["key"],
                "session": session,
            }
        )
        ready = receive("restart")
        if client:
            grant = ready["client"]
            result = {
                "port": grant["port"],
                "token": grant["bearer"],
                "session": grant["session"],
            }
            if confirm_on_client:
                result["hostFingerprint"] = encode(grant["fingerprint"])
            return result
        return None

    def restart_gateway():
        if client:
            reply({})
            receive("restarting")
        restart()
        host.verify_active(device, True)
        reply({})
        receive("revoke")

    def revoke():
        host.rpc("device.token.revoke", deviceId=device)
        host.verify_active(device, False)
        if not host.request(f"/api/auth/api-keys/{key_id}", method="DELETE")["ok"]:
            raise RuntimeError("Operator key revocation failed")
        reply({})
        if client:
            receive("revoked")

    if client:
        code = request["clientCode"] if confirm_on_client else None
        native_client(
            client,
            code,
            encode(fresh["fingerprint"]),
            confirm,
            restart_gateway,
            revoke,
            hosted=hosted,
        )
        reply({})
    else:
        confirm(None)
        restart_gateway()
        revoke()


def run(binary, gateway, port, env, root, moltis, client, confirm_on_client, hosted):
    with contextlib.ExitStack() as servers:

        def restart():
            servers.close()
            servers.enter_context(gateway())

        restart()
        host = Gateway(port, moltis, env, root)
        probe_env = {"PROOF_PAIRING": "1", "PROOF_GATEWAY_PORT": str(port)}
        if hosted:
            probe_env["PROOF_HOSTED"] = "1"
        if client:
            probe_env["PROOF_EXTERNAL_CLIENT"] = "1"
        with subprocess.Popen(
            [binary],
            cwd=root,
            env=probe_env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        ) as probe:
            try:
                exercise(probe, host, restart, client, confirm_on_client, hosted)
                probe.stdin.close()
                if probe.wait(timeout=15):
                    raise RuntimeError("Pairing lifecycle failed")
            finally:
                if probe.poll() is None:
                    # Release the Rust runtime's blocking stdin read so a failed
                    # dial can report its error before the launcher shuts down.
                    with contextlib.suppress(BrokenPipeError):
                        probe.stdin.close()
                    try:
                        probe.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        probe.kill()
