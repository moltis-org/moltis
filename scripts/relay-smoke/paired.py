"""Drive the scoped relay_grants test and local Sheprd probe from a native client."""

import argparse
import contextlib
import json
import secrets
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from lifecycle import encode, invitation, native_client, scan


@contextlib.contextmanager
def child(args, root, **env):
    # No inherited credentials, discovery settings or hosted relay flags.
    with subprocess.Popen(
        args, cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE
    ) as process:
        try:
            yield process
            if process.wait(timeout=10):
                raise RuntimeError("Local pairing process failed")
        finally:
            if process.poll() is None:
                process.kill()


def receive(stream, operation=None):
    line = stream.readline()
    if not line:
        raise RuntimeError(f"Fixture ended before {operation or 'reply'}")
    result = json.loads(line)
    if operation and result.get("op") != operation:
        raise RuntimeError(f"Expected {operation}")
    return result


def send(stream, data):
    stream.write(json.dumps(data).encode() + b"\n")
    stream.flush()


def exercise(stack, root, listener, probe_path, command):
    def connect():
        connection, _ = listener.accept()
        stack.enter_context(connection)
        connection.settimeout(15)
        return stack.enter_context(connection.makefile("rwb"))

    host = connect()
    port = receive(host)["port"]
    probe = stack.enter_context(
        child(
            [probe_path],
            root,
            PROOF_PAIRING="1",
            PROOF_GATEWAY_PORT=str(port),
            PROOF_GRANT_AUTHORITY="1",
            PROOF_EXTERNAL_CLIENT="1",
            TOKIO_WORKER_THREADS="2",
        )
    )
    short = receive(probe.stdout, "short")
    relay = short["relay"]
    expired = invitation(short)
    send(probe.stdin, scan(expired, relay))
    fresh = receive(probe.stdout, "fresh")
    try:
        scan(expired, relay)
    except TimeoutError:
        print("Expired invitation rejected")
    else:
        raise RuntimeError("Expired invitation was accepted")
    deadline = time.monotonic() + fresh["seconds"]
    send(probe.stdin, scan(invitation(fresh), relay))
    request = receive(probe.stdout, "request")

    def confirm(code):
        if time.monotonic() >= deadline or not secrets.compare_digest(
            code, request["hostCode"].encode()
        ):
            return None
        send(probe.stdin, {})
        confirmed = receive(probe.stdout, "confirmed")
        send(
            host,
            {
                "op": "prepare",
                "fingerprint": fresh["fingerprint"],
                "peer": request["peer"],
                "dial": confirmed["dial"],
            },
        )
        pending = receive(host)
        send(probe.stdin, pending)
        send(host, receive(probe.stdout, "ack"))
        send(probe.stdin, receive(host))
        client = receive(probe.stdout, "restart")["client"]
        if (
            client["fingerprint"] != fresh["fingerprint"]
            or client["session"] != pending["session"]
            or not secrets.compare_digest(client["bearer"], pending["bearer"])
        ):
            raise RuntimeError("Confirmed client grant mismatch")
        return {
            "port": client["port"],
            "session": client["session"],
            "hostFingerprint": encode(client["fingerprint"]),
            "token": client["bearer"],
        }

    def require(action, result):
        send(host, {"op": action})
        if receive(host) != {result: True}:
            raise RuntimeError(f"Host did not confirm {action}")

    def restart():
        nonlocal host
        send(probe.stdin, {})
        receive(probe.stdout, "restarting")
        send(host, {"op": "restart"})
        host = connect()
        if receive(host)["port"] != port:
            raise RuntimeError("Gateway changed port")
        send(probe.stdin, {})
        receive(probe.stdout, "revoke")

    def revoke():
        require("revoke", "revoked")
        send(probe.stdin, {})
        receive(probe.stdout, "revoked")

    native_client(
        command,
        request["clientCode"],
        encode(fresh["fingerprint"]),
        confirm,
        restart,
        revoke,
        hosted=False,
        approval_steps=(
            ("/approval", lambda: require("approval", "requested")),
            ("/approved", lambda: require("approved", "approved")),
        ),
    )
    send(probe.stdin, {})
    send(host, {"op": "done"})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gateway-test", required=True, type=Path)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--client", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if not args.client:
        parser.error("--client requires a command")
    with tempfile.TemporaryDirectory() as root, contextlib.ExitStack() as stack:
        listener = stack.enter_context(socket.socket(socket.AF_UNIX))
        path = str(Path(root) / "host")
        listener.bind(path)
        listener.listen(1)
        listener.settimeout(15)
        stack.enter_context(
            child(
                [
                    args.gateway_test.resolve(strict=True),
                    "--exact",
                    "native::native_grant_restart",
                    "--nocapture",
                ],
                root,
                MOLTIS_TEST_PAIRED_SOCKET=path,
            )
        )
        exercise(stack, root, listener, args.probe.resolve(strict=True), args.client)
    print("Scoped approval, gateway restart, grant revocation and denied redial passed")


if __name__ == "__main__":
    main()
