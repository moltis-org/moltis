"""Exercise the production daemon with a disposable identity and a real peer."""

import argparse
import json
import os
import pathlib
import secrets
import shutil
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

import build_host
import lifecycle
import run

API = "/api/sheprd-relay/status"


def wait(host, phase):
    for _ in range(100):
        status = host.request(API, method="GET")
        if status["phase"] == phase:
            return status
        time.sleep(0.1)
    raise RuntimeError(f"expected {phase}, got {status['phase']}")


def require_local_admin(host, daemon, env, root):
    reader = lifecycle.create_key(daemon, env, root, "test-reader", "operator.read")
    for key, extra in [(reader, {}), (host.key, {"X-Forwarded-For": "192.0.2.1"})]:
        request = urllib.request.Request(
            host.origin + API,
            headers={"Authorization": "Bearer " + key, **extra},
        )
        try:
            with urllib.request.urlopen(request, timeout=5):
                raise RuntimeError("non-local or unprivileged relay control succeeded")
        except urllib.error.HTTPError as error:
            assert error.code == 403


def ios_client(host, command):
    def invite():
        off = wait(host, "off")
        host.request(API, {"id": off["id"], "action": "pair"})
        return wait(host, "inviting")["invitation"]

    def confirm(code):
        current = wait(host, "confirm")
        if not secrets.compare_digest(code, current["code"].encode()):
            return None
        host.request(API, {"id": current["id"], "action": "approve"})
        return True

    def revoke():
        paired = wait(host, "online")
        host.request(API, {"id": paired["id"], "action": "revoke"})
        wait(host, "off")

    with lifecycle.Controls() as controls:
        env = dict(
            os.environ,
            TEST_RUNNER_MOLTIS_TEST_CONTROL_PORT=str(controls.server_port),
            TEST_RUNNER_MOLTIS_TEST_CONTROL_TOKEN=controls.token,
        )
        with subprocess.Popen(command, env=env) as client:
            try:
                controls.wait_for(client, "/invitation", invite)
                controls.wait_for(client, "/confirm", confirm)
                controls.wait_for(client, "/revoke", revoke)
                controls.wait_for(client, "/done", lambda: None)
                if client.wait(timeout=45):
                    raise RuntimeError("Native enrollment test failed")
            finally:
                if client.poll() is None:
                    client.terminate()


def exercise(daemon, helper, root, hosted, ios):
    data = root / "data"
    config = root / "config"
    data.mkdir()
    config.mkdir()
    (data / ".onboarded").touch()
    (config / "moltis.toml").write_text(
        "[auth]\nvault_enabled = false\n[tools.browser]\nenabled = false\n"
    )
    env = {
        "HOME": str(root),
        "PATH": os.defpath,
        "MOLTIS_CONFIG_DIR": str(config),
        "MOLTIS_DATA_DIR": str(data),
        "MOLTIS_PASSWORD": secrets.token_urlsafe(32),
        "MOLTIS_NO_TLS": "true",
    }
    port = run.free_port()

    def gateway():
        return run.serve(
            [daemon, "--no-tls", "--bind", "127.0.0.1", "--port", str(port)],
            env,
            root / "gateway.log",
            root,
            f"http://127.0.0.1:{port}/health",
        )

    if ios:
        with gateway():
            ios_client(lifecycle.Gateway(port, daemon, env, root), ios)
        return

    with subprocess.Popen(
        [helper, data, *(["--hosted"] if hosted else [])],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        env=env,
        text=True,
    ) as peer:

        def receive():
            line = peer.stdout.readline().strip()
            if not line:
                raise RuntimeError("test device disconnected")
            return line

        def send(value):
            peer.stdin.write(value + "\n")
            peer.stdin.flush()

        try:
            assert receive() == "ready"
            with gateway():
                host = lifecycle.Gateway(port, daemon, env, root)
                require_local_admin(host, daemon, env, root)
                off = wait(host, "off")
                host.request(API, {"id": off["id"], "action": "pair"})
                invite = wait(host, "inviting")
                assert invite["qr"]
                assert (data / "sheprd-relay.key").stat().st_mode & 0o077 == 0
                host.request(API, {"id": invite["id"], "action": "cancel"})
                off = wait(host, "off")
                host.request(API, {"id": off["id"], "action": "pair"})
                current = wait(host, "inviting")
                assert current["invitation"] != invite["invitation"]
                fields = lifecycle.scan(
                    current["invitation"], "https://sfo3.relay.sheprd.org"
                )
                send(json.dumps(fields))
                code = receive()
                confirm = wait(host, "confirm")
                assert confirm["code"] == code and not confirm["invitation"]
                try:
                    host.request(API, {"id": invite["id"], "action": "approve"})
                except urllib.error.HTTPError as error:
                    assert error.code == 409
                else:
                    raise RuntimeError("stale approval succeeded")
                host.request(API, {"id": confirm["id"], "action": "approve"})
                assert receive() == "activated"
                paired = wait(host, "online")
                for op in ("anonymous", "admin", "sessions"):
                    send(op)
                    assert receive() == "ok"
            with gateway():
                restored = wait(host, "online")
                assert restored["device"] == paired["device"]
                send("sessions")
                assert receive() == "ok"
                send("chat")
                assert receive() == "ok"
                send("upload")
                assert receive() == "ok"
                host.request(API, {"id": restored["id"], "action": "revoke"})
                wait(host, "off")
                send("revoked")
                assert receive() == "offline"
                assert peer.wait(timeout=5) == 0

                # A corrupt identity must be diagnosable without logging its contents.
                marker = secrets.token_hex(16)
                (data / "sheprd-relay.key").write_text(marker)
                off = wait(host, "off")
                host.request(API, {"id": off["id"], "action": "pair"})
                failed = wait(host, "failed")
                assert not failed["invitation"] and not failed["code"]
            logs = (root / "gateway.log").read_bytes()
            assert b"helper_identity" in logs
            assert marker.encode() not in logs
        finally:
            peer.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=pathlib.Path)
    parser.add_argument(
        "--hosted",
        action="store_true",
        help="Use the daemon's sibling moltis-relay and the public San Francisco relay",
    )
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--checkout", type=pathlib.Path)
    source.add_argument("--fixture", type=pathlib.Path)
    source.add_argument(
        "--ios", nargs=argparse.REMAINDER, help="Hosted simulator test command"
    )
    args = parser.parse_args()
    if args.ios is not None and (not args.ios or not args.hosted):
        parser.error("--ios requires --hosted and a simulator test command")
    with tempfile.TemporaryDirectory(prefix="moltis-host-test-") as tmp:
        root = pathlib.Path(tmp)
        helper = root / ("test-peer" if args.hosted else "moltis-relay")
        daemon = root / "moltis"
        shutil.copy2(args.daemon, daemon)
        if args.hosted:
            shutil.copy2(args.daemon.with_name("moltis-relay"), root / "moltis-relay")
        if args.fixture:
            shutil.copy2(args.fixture, helper)
        elif args.checkout:
            build_host.build(args.checkout, helper, fixture=True)
        exercise(daemon, helper, root, args.hosted, args.ios)
        print("Relay pairing, scoped access, recovery and revocation passed")


if __name__ == "__main__":
    main()
