"""Host-side control of a disposable Moltis gateway for the local pairing proof."""

import base64
import contextlib
import datetime as dt
import json
import re
import secrets
import subprocess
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


def scan(text, local_relay):
    scheme, _, data = text.partition(":")
    wire = json.loads(decode(data))
    if scheme != "moltis-pair" or wire["v"] != 1 or wire["relays"] != [local_relay]:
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


def exercise(probe, host, restart):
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

    short = receive("short")
    expired = invitation(short)
    reply(scan(expired, short["relay"]))
    fresh = receive("fresh")
    try:
        scan(expired, short["relay"])
    except TimeoutError:
        pass
    else:
        raise RuntimeError("Client accepted an expired invitation")
    reply(scan(invitation(fresh), fresh["relay"]))

    device = encode(receive("request")["peer"])
    pending = host.rpc(
        "node.pair.request", deviceId=device, displayName="Relay proof", platform="ios"
    )
    requests = host.rpc("node.pair.list")
    if [(r["id"], r["deviceId"]) for r in requests] != [(pending["id"], device)]:
        raise RuntimeError("Authenticated tunnel peer missing from pending devices")
    host.verify_active(device, False)
    reply({})
    receive("confirmed")
    approved = host.rpc("device.pair.approve", id=pending["id"])
    host.verify_active(device, True)
    if host.rpc("node.pair.list"):
        raise RuntimeError("Approved request still pending")
    key = host.request(
        "/api/auth/api-keys",
        {"label": device, "scopes": ["operator.read", "operator.write"]},
    )
    session = "session:" + secrets.token_hex(16)
    host.rpc("sessions.switch", key=session)
    reply(
        {
            "device": device,
            "token": approved["deviceToken"],
            "bearer": key["key"],
            "session": session,
        }
    )

    receive("restart")
    restart()
    host.verify_active(device, True)
    reply({})
    receive("revoke")
    host.rpc("device.token.revoke", deviceId=device)
    host.verify_active(device, False)
    if not host.request(f"/api/auth/api-keys/{key['id']}", method="DELETE")["ok"]:
        raise RuntimeError("Operator key revocation failed")
    reply({})


def run(binary, gateway, port, env, root, moltis):
    with contextlib.ExitStack() as servers:

        def restart():
            servers.close()
            servers.enter_context(gateway())

        restart()
        host = Gateway(port, moltis, env, root)
        with subprocess.Popen(
            [binary],
            cwd=root,
            env={"PROOF_PAIRING": "1", "PROOF_GATEWAY_PORT": str(port)},
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        ) as probe:
            try:
                exercise(probe, host, restart)
                probe.stdin.close()
                if probe.wait(timeout=15):
                    raise RuntimeError("Pairing lifecycle failed")
            finally:
                if probe.poll() is None:
                    probe.kill()
