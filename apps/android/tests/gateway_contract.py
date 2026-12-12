"""Compile the app's gateway client and exercise it against an isolated local Moltis."""
import argparse
import json
import os
import re
import secrets
import shutil
import socket
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
from threading import Event, Thread
from urllib.error import URLError
from urllib.request import Request, urlopen

parser = argparse.ArgumentParser()
parser.add_argument("--android-runtime", type=Path, required=True, help="Android framework runtime jar containing org.json")
parser.add_argument("--android-sdk", help="Android SDK boot classpath for javac")
parser.add_argument("--socket-classpath", help="Resolved Android WebSocket runtime dependencies")
parser.add_argument("--relay", action="store_true", help="Use the pre-enrolled Sheprd relay fixture")
parser.add_argument("--model", type=Path, help="Existing local chat GGUF for token streaming")
args = parser.parse_args()
tests = Path(__file__).resolve().parent
jdk = Path(os.environ["JAVA_HOME"]) / "bin"
binary = shutil.which("moltis")
if not binary and not args.relay:
    raise SystemExit("Install Moltis or add a workspace build to PATH")

def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


with tempfile.TemporaryDirectory(prefix="moltis-android-test-") as temp, ExitStack() as resources:
    root = Path(temp)
    sources = tests.parent / "src/main/java/org/moltis/android"
    jars = [str(args.android_runtime)]
    files = [tests / "GatewayContract.java", tests / "InvitationContract.java"]
    if args.socket_classpath:
        jars.append(args.socket_classpath)
        files.extend([*sources.glob("*.java"), tests / "SocketContract.java"])
    else:
        files.extend(sources / f"{name}.java" for name in
                     ("Gateway", "AlertRoute", "PairingInvitation", "Attachment", "ServerStore", "ScreenOwner"))
    # Instrumented Android runtimes provide executable org.json, but their
    # framework classes need extra test machinery. Compile against SDK stubs.
    sdk = args.android_sdk
    if not sdk and (home := os.environ.get("ANDROID_HOME")):
        platform = Path(home) / "platforms/android-35/android.jar"
        if platform.is_file():
            sdk = str(platform)
    compile_path = [sdk or jars[0], *jars[1:]]
    subprocess.run([jdk / "javac", "-cp", os.pathsep.join(compile_path), "-d", root, *files], check=True)
    subprocess.run([jdk / "java", "-cp", os.pathsep.join([str(root), *jars]),
                    "org.moltis.android.InvitationContract"], check=True, timeout=10)
    if args.relay:
        subprocess.run([jdk / "java", "-cp", os.pathsep.join([str(root), *jars]),
                        "org.moltis.android.SocketContract", "--relay"], check=True, timeout=110)
        raise SystemExit(0)

    # Reproduce the legacy on-disk history layout, which current servers also read.
    sessions = root / "data" / "sessions"
    sessions.mkdir(parents=True)
    (sessions / "main.jsonl").write_text(json.dumps({"role": "user", "content": "Android contract fixture"}) + "\n")
    # Over the 2 MiB switch budget. The gateway retains the newest 120 rows.
    with (sessions / "android-long.jsonl").open("w") as history:
        for index in range(124):
            row = {"role": "user", "content": f"row-{index:03d} " + "x" * 17_400}
            print(json.dumps(row), file=history)
    config = root / "config"
    config.mkdir()
    contents = '[tools.exec]\napproval_mode = "always"\n[tools.exec.sandbox]\nmode = "off"\n'
    if args.model:
        model_port = free_port()
        with (root / "model.log").open("w") as log:
            model = subprocess.Popen(
                ["llama-server", "--host", "127.0.0.1", "--port", str(model_port),
                 "-m", args.model.resolve(), "-a", "android-test", "-c", "16384", "-np", "1",
                 "--reasoning", "off", "-n", "64", "-t", "2", "-tb", "2", "--no-webui"],
                cwd=root, env={"HOME": str(root), "PATH": os.environ["PATH"]}, stdout=log, stderr=log,
            )
        resources.callback(stop, model)
        for _ in range(120):
            if model.poll() is not None:
                raise RuntimeError("Local inference process exited: " + (root / "model.log").read_text()[-1600:])
            try:
                with urlopen(f"http://127.0.0.1:{model_port}/health", timeout=1):
                    break
            except URLError:
                time.sleep(0.25)
        else:
            raise RuntimeError("Local inference startup timed out")
        contents += f"""
[providers]
offered = ["custom-android"]
[providers.custom-android]
enabled = true
api_key = "local-test"
base_url = "http://127.0.0.1:{model_port}/v1"
models = ["android-test"]
fetch_models = false
[tools]
registry_mode = "lazy"
[tools.browser]
enabled = false
[tools.policy]
deny = ["*"]
"""
        (root / "data" / ".onboarded").touch()
        (root / "data" / "IDENTITY.md").write_text("---\nname: Android test\n---\n")
        (root / "data" / "USER.md").write_text("---\nname: Test device\n---\n")
    (config / "moltis.toml").write_text(contents)
    port = free_port()
    base = f"http://127.0.0.1:{port}"
    cmd = [binary, "--config-dir", config, "--data-dir", root / "data"]
    env = {k: os.environ[k] for k in ("PATH", "TMPDIR", "MOLTIS_SHARE_DIR") if k in os.environ}
    env["HOME"] = str(root)
    env["TOKIO_WORKER_THREADS"] = "2"
    env["MOLTIS_PASSWORD"] = secrets.token_urlsafe(32)
    with open(root / "gateway.log", "w") as log:
        def start_gateway():
            return subprocess.Popen(cmd + ["--no-tls", "--bind", "127.0.0.1", "--port", str(port), "gateway"],
                                   env=env, cwd=root, stdout=log, stderr=log)
        process = start_gateway()
        try:
            for _ in range(100):
                if process.poll() is not None:
                    raise RuntimeError(f"Gateway exited during startup ({process.returncode})")
                try:
                    with urlopen(base + "/health", timeout=1) as response:
                        if response.status == 200:
                            break
                except URLError:
                    time.sleep(0.2)
            else:
                raise RuntimeError("Gateway health endpoint timed out")
            created = subprocess.run(cmd + ["auth", "create-api-key", "--label", "Android contract", "--scopes", "operator.read,operator.write"],
                                     cwd=root, env=env, capture_output=True, text=True, check=True)
            key = re.search(r"^\s*(mk_[\w-]+)\s*$", created.stdout, flags=re.MULTILINE)
            if not key:
                raise RuntimeError("Moltis did not return an API key")
            client = [jdk / "java", "-cp", os.pathsep.join([str(root), str(args.android_runtime)]),
                      "org.moltis.android.GatewayContract", base]
            subprocess.run(client, input=key[1] + "\n", text=True, check=True)
            def revoke_key():
                key_id = re.search(r"ID:\s*(\d+)", created.stdout)[1]
                login = Request(base + "/api/auth/login", data=json.dumps({"password": env["MOLTIS_PASSWORD"]}).encode(),
                                headers={"Content-Type": "application/json"})
                with urlopen(login, timeout=10) as response:
                    cookie = response.headers["Set-Cookie"].split(";", 1)[0]
                revoke = Request(base + "/api/auth/api-keys/" + key_id, method="DELETE", headers={"Cookie": cookie})
                with urlopen(revoke, timeout=10) as response:
                    if not json.load(response)["ok"]:
                        raise AssertionError("Disposable server failed to revoke test key")

            if args.socket_classpath:
                approved = subprocess.run(cmd + ["auth", "create-api-key", "--label", "Test approvals", "--scopes",
                                                 "operator.read,operator.write,operator.approvals"], cwd=root,
                                          env=env, capture_output=True, text=True, check=True)
                full = re.search(r"^\s*(mk_[\w-]+)\s*$", approved.stdout, flags=re.MULTILINE)
                if not full:
                    raise RuntimeError("Missing scoped approval credential")
                marker = root / "restart"
                finished = Event()
                gateway = [process]

                def restart_requested():
                    while not finished.wait(0.05):
                        if marker.exists():
                            stop(gateway[0])
                            gateway[0] = start_gateway()
                            break
                    while not finished.wait(0.05):
                        if marker.with_suffix(".revoke").exists():
                            revoke_key()
                            return

                restarter = Thread(target=restart_requested)
                restarter.start()
                try:
                    subprocess.run([jdk / "java", "-cp", os.pathsep.join([str(root), *jars]),
                                    "org.moltis.android.SocketContract", base, marker, *(["stream"] if args.model else [])],
                                   input=full[1] + "\n" + key[1] + "\n", text=True, check=True, timeout=235)
                finally:
                    finished.set()
                    restarter.join()
                    process = gateway[0]
            else:
                revoke_key()
            subprocess.run(client + ["revoked"], input=key[1] + "\n", text=True, check=True)
        finally:
            stop(process)
