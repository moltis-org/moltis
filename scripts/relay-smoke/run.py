import argparse
import contextlib
import json
import os
import pathlib
import secrets
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request

import lifecycle

SOURCE = pathlib.Path(__file__).resolve().parent


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


@contextlib.contextmanager
def serve(args, env, path, cwd, health):
    with (
        path.open("wb") as log,
        subprocess.Popen(args, stdout=log, stderr=log, env=env, cwd=cwd) as proc,
    ):
        try:
            for _ in range(240):
                if proc.poll() is not None:
                    raise RuntimeError(path.name + " exited")
                try:
                    with urllib.request.urlopen(health, timeout=1) as res:
                        if res.status == 200:
                            break
                except OSError:
                    pass
                time.sleep(0.25)
            else:
                raise RuntimeError(path.name + " readiness timed out")
            yield
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=4)
            except subprocess.TimeoutExpired:
                proc.kill()


def run(probe, model, hosted, moltis, inference, client):
    with tempfile.TemporaryDirectory(prefix="moltis-relay-state-") as tmp:
        root = pathlib.Path(tmp)
        env = {
            "PATH": os.defpath,
            "HOME": tmp,
            "MOLTIS_CONFIG_DIR": str(root / "config"),
            "MOLTIS_DATA_DIR": str(root / "data"),
            "MOLTIS_PASSWORD": secrets.token_urlsafe(32),
            "MOLTIS_NO_TLS": "true",
            "MOLTIS_BEHIND_PROXY": "true",
        }
        model_port, gateway_port = free_port(), free_port()
        while gateway_port == model_port:
            gateway_port = free_port()
        (root / "config").mkdir()
        (root / "data").mkdir()
        (root / "data/.onboarded").touch()
        (root / "data/IDENTITY.md").write_text("---\nname: Relay test\n---\n")
        (root / "data/USER.md").write_text("---\nname: Test device\n---\n")
        (root / "config/moltis.toml").write_text(f"""[auth]
vault_enabled = false
[providers]
offered = ["custom-relay-proof"]
[providers.custom-relay-proof]
enabled = true
api_key = "local-test"
base_url = "http://127.0.0.1:{model_port}/v1"
models = ["relay-proof"]
fetch_models = false
[tools]
registry_mode = "lazy"
[tools.browser]
enabled = false
[tools.policy]
deny = ["*"]
""")

        def gateway():
            return serve(
                [
                    moltis,
                    "--no-tls",
                    "--bind",
                    "127.0.0.1",
                    "--port",
                    str(gateway_port),
                ],
                env,
                root / "gateway.log",
                root,
                f"http://127.0.0.1:{gateway_port}/health",
            )

        if model is None:
            lifecycle.run(probe, gateway, gateway_port, env, root, moltis)
            return
        with (
            serve(
                [
                    inference,
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(model_port),
                    "-m",
                    str(model),
                    "-a",
                    "relay-proof",
                    "-c",
                    "16384",
                    "-np",
                    "1",
                    "--reasoning",
                    "off",
                    "-n",
                    "96",
                    "-t",
                    "2",
                    "-tb",
                    "2",
                    "-ngl",
                    "auto",
                    "--no-webui",
                ],
                env,
                root / "inference.log",
                root,
                f"http://127.0.0.1:{model_port}/health",
            ),
            gateway(),
        ):
            key = lifecycle.create_key(
                moltis, env, root, "relay-proof", "operator.read,operator.write"
            )
            session_key = "session:" + secrets.token_hex(16)
            init_req = urllib.request.Request(
                f"http://127.0.0.1:{gateway_port}/api/rpc",
                data=json.dumps(
                    {
                        "id": "setup",
                        "method": "sessions.switch",
                        "params": {"key": session_key},
                    }
                ).encode(),
                headers={
                    "Authorization": "Bearer " + key,
                    "Content-Type": "application/json",
                },
            )
            with urllib.request.urlopen(init_req, timeout=10) as res:
                if not json.load(res).get("ok"):
                    raise RuntimeError("Could not initialize test session")
            test_env = dict(
                env,
                PROOF_API_KEY=key,
                PROOF_GATEWAY_PORT=str(gateway_port),
                PROOF_SESSION=session_key,
            )
            if hosted:
                test_env["PROOF_HOSTED"] = "1"
            if not client:
                subprocess.run([probe], env=test_env, cwd=root, check=True)
                return
            test_env["PROOF_EXTERNAL_CLIENT"] = "1"
            with subprocess.Popen(
                [probe],
                env=test_env,
                cwd=root,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            ) as fixture:
                try:
                    for line in fixture.stdout:
                        if not line.startswith("{"):
                            print(line, end="", flush=True)
                            continue
                        port = json.loads(line)["port"]
                        runner_env = dict(
                            os.environ,
                            TEST_RUNNER_MOLTIS_TEST_PORT=str(port),
                            TEST_RUNNER_MOLTIS_TEST_TOKEN=key,
                            TEST_RUNNER_MOLTIS_TEST_SESSION=session_key,
                        )
                        subprocess.run(client, env=runner_env, check=True, timeout=120)
                        break
                    else:
                        raise RuntimeError(
                            "Relay fixture exited before the client could connect"
                        )
                finally:
                    fixture.stdin.close()
                if fixture.wait(timeout=5):
                    raise RuntimeError("Relay fixture failed")


def build_probe(sheprd, build):
    manifest = (SOURCE / "Cargo.toml.in").read_text()
    for marker, crate in [
        ("@RELAY@", "sheprd-relay"),
        ("@TUNNEL@", "sheprd-tunnel"),
    ]:
        manifest = manifest.replace(marker, json.dumps(str(sheprd / "crates" / crate)))
    (build / "Cargo.toml").write_text(manifest)
    for source in ["probe.rs", "pairing.rs", "Cargo.lock"]:
        shutil.copyfile(SOURCE / source, build / source)
    subprocess.run(
        [
            "cargo",
            "+1.99.0",
            "build",
            "--release",
            "--locked",
            "-j2",
            "--target-dir",
            str(build / "target"),
        ],
        cwd=build,
        env=dict(os.environ, CARGO_BUILD_BUILD_DIR=str(build / "target/build")),
        check=True,
    )
    return build / "target/release/moltis-relay-proof"


def main():
    parser = argparse.ArgumentParser(
        description="Run an isolated chat or pairing test through a real Sheprd relay."
    )
    parser.add_argument(
        "--sheprd", type=pathlib.Path, required=True, help="Sheprd reference checkout"
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--model",
        type=pathlib.Path,
        help="Local chat GGUF for llama-server",
    )
    mode.add_argument(
        "--pairing-only",
        action="store_true",
        help="Test enrollment and revocation on a local relay without inference",
    )
    parser.add_argument(
        "--moltis", default="moltis", help="Moltis binary with GraphQL support"
    )
    parser.add_argument(
        "--hosted", action="store_true", help="Use the hosted San Francisco relay"
    )
    parser.add_argument(
        "--client",
        nargs=argparse.REMAINDER,
        help="Run a simulator test command against the verified relay proxy (last option)",
    )
    args = parser.parse_args()
    moltis = shutil.which(args.moltis)
    inference = shutil.which("llama-server")
    if args.pairing_only and (args.hosted or args.client is not None):
        parser.error("--pairing-only runs on loopback without an external client")
    if not moltis:
        parser.error("Supply a Moltis binary with --moltis or on PATH.")
    if args.model and not (inference and args.model.is_file()):
        parser.error("Supply a local GGUF and llama-server on PATH for chat.")
    sheprd = args.sheprd.resolve()
    revision = subprocess.check_output(
        ["git", "-C", sheprd, "rev-parse", "HEAD"], text=True
    ).strip()
    if revision != "137fec72cbeac8459009d87b2e22e0b7b372b632":
        parser.error("Use the Sheprd revision specified in README.md.")
    with tempfile.TemporaryDirectory(prefix="moltis-relay-build-") as tmp:
        build = pathlib.Path(tmp)
        run(
            build_probe(sheprd, build),
            args.model.resolve() if args.model else None,
            args.hosted,
            str(pathlib.Path(moltis).resolve()),
            inference,
            args.client,
        )


if __name__ == "__main__":
    main()
