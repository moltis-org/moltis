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
import urllib.error
import urllib.request

import lifecycle

SOURCE = pathlib.Path(__file__).resolve().parent


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def startup_error(path, reason):
    # Keep diagnostics out of CI output. Logs can contain gateway setup codes.
    with (
        tempfile.NamedTemporaryFile(
            prefix="moltis-relay-", suffix="-" + path.name, delete=False
        ) as saved,
        path.open("rb") as source,
    ):
        shutil.copyfileobj(source, saved)
    return RuntimeError(
        f"{path.name} {reason}. Private startup log saved at {saved.name}"
    )


@contextlib.contextmanager
def serve(args, env, path, cwd, health, *, readiness_attempts=240):
    with (
        path.open("wb") as log,
        subprocess.Popen(args, stdout=log, stderr=log, env=env, cwd=cwd) as proc,
    ):
        try:
            # Both readiness URLs point at the disposable loopback services.
            local = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            last_probe = "no response"
            for _ in range(readiness_attempts):
                if proc.poll() is not None:
                    raise startup_error(path, f"exited with status {proc.returncode}")
                try:
                    with local.open(health, timeout=1) as res:
                        if res.status == 200:
                            break
                        last_probe = f"HTTP {res.status}"
                except urllib.error.HTTPError as exc:
                    last_probe = f"HTTP {exc.code}"
                    exc.close()
                except OSError as exc:
                    # Retry during startup. Do not expose URLs or response bodies.
                    last_probe = type(exc).__name__
                time.sleep(0.25)
            else:
                raise startup_error(path, f"readiness timed out ({last_probe})")
            yield
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=4)
            except subprocess.TimeoutExpired:
                proc.kill()


def run(
    probe,
    model,
    hosted,
    moltis,
    inference,
    client,
    *,
    confirm_on_client=False,
    model_port=None,
):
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
        model_port, gateway_port = model_port or free_port(), free_port()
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
            if client:
                with (root / "config/moltis.toml").open("a") as config:
                    config.write('[tools.exec]\napproval_mode = "always"\n')
            lifecycle.run(
                probe,
                gateway,
                gateway_port,
                env,
                root,
                moltis,
                client,
                confirm_on_client,
                hosted,
            )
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
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--sheprd", type=pathlib.Path, help="Sheprd reference checkout")
    source.add_argument(
        "--built-probe",
        type=pathlib.Path,
        help="Reuse a trusted relay probe built from this revision instead of building it",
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
        help="Test enrollment, reconnect and live revocation without starting inference",
    )
    parser.add_argument(
        "--moltis", default="moltis", help="Moltis binary with GraphQL support"
    )
    parser.add_argument(
        "--hosted", action="store_true", help="Use the hosted San Francisco relay"
    )
    parser.add_argument(
        "--confirm-on-client",
        action="store_true",
        help="Require native confirmation before issuing a pairing grant",
    )
    parser.add_argument(
        "--model-port",
        type=int,
        help="Use a test llama-server on loopback with alias relay-proof during pairing",
    )
    parser.add_argument(
        "--client",
        nargs=argparse.REMAINDER,
        help="Run a simulator test command against the verified relay proxy (last option)",
    )
    args = parser.parse_args()
    moltis = shutil.which(args.moltis)
    inference = shutil.which("llama-server")
    if args.client == []:
        parser.error("--client requires a command")
    if (args.confirm_on_client or args.model_port is not None) and not (
        args.pairing_only and args.client
    ):
        parser.error(
            "--confirm-on-client and --model-port require --pairing-only and --client"
        )
    if args.model_port is not None and not 1 <= args.model_port <= 65535:
        parser.error("--model-port must be a valid TCP port")
    if not moltis:
        parser.error("Supply a Moltis binary with --moltis or on PATH.")
    if args.model and not (inference and args.model.is_file()):
        parser.error("Supply a local GGUF and llama-server on PATH for chat.")
    with contextlib.ExitStack() as resources:
        if args.built_probe:
            probe = args.built_probe.resolve()
            if not probe.is_file() or not os.access(probe, os.X_OK):
                parser.error("--built-probe must point to an executable")
        else:
            sheprd = args.sheprd.resolve()
            revision = subprocess.check_output(
                ["git", "-C", sheprd, "rev-parse", "HEAD"], text=True
            ).strip()
            if revision != "137fec72cbeac8459009d87b2e22e0b7b372b632":
                parser.error("Use the Sheprd revision specified in README.md.")
            tmp = resources.enter_context(
                tempfile.TemporaryDirectory(prefix="moltis-relay-build-")
            )
            probe = build_probe(sheprd, pathlib.Path(tmp))
        run(
            probe,
            args.model.resolve() if args.model else None,
            args.hosted,
            str(pathlib.Path(moltis).resolve()),
            inference,
            args.client,
            confirm_on_client=args.confirm_on_client,
            model_port=args.model_port,
        )


if __name__ == "__main__":
    main()
