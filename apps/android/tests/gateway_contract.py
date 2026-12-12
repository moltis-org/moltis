"""Compile the app's gateway client and exercise it against an isolated local Moltis."""
import argparse
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import subprocess
import tempfile
import time
from urllib.error import URLError
from urllib.request import Request, urlopen

parser = argparse.ArgumentParser()
parser.add_argument("--android-runtime", type=Path, required=True, help="Android framework runtime jar containing org.json")
args = parser.parse_args()
tests = Path(__file__).resolve().parent
jdk = Path(os.environ["JAVA_HOME"]) / "bin"
binary = shutil.which("moltis")
if not binary:
    raise SystemExit("Install Moltis or add a workspace build to PATH")

with tempfile.TemporaryDirectory(prefix="moltis-android-test-") as temp:
    root = Path(temp)
    # Reproduce the legacy on-disk history layout, which current servers also read.
    sessions = root / "data" / "sessions"
    sessions.mkdir(parents=True)
    (sessions / "main.jsonl").write_text(json.dumps({"role": "user", "content": "Android contract fixture"}) + "\n")
    config = root / "config"
    config.mkdir()
    (config / "moltis.toml").write_text('[tools.exec.sandbox]\nmode = "off"\n')
    subprocess.run([jdk / "javac", "-cp", args.android_runtime, "-d", root,
                    tests.parent / "src/main/java/org/moltis/android/Gateway.java", tests / "GatewayContract.java"], check=True)
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    cmd = [binary, "--config-dir", config, "--data-dir", root / "data"]
    env = {k: os.environ[k] for k in ("PATH", "TMPDIR", "MOLTIS_SHARE_DIR") if k in os.environ}
    env["MOLTIS_PASSWORD"] = secrets.token_urlsafe(32)
    with open(root / "gateway.log", "w") as log:
        process = subprocess.Popen(cmd + ["--no-tls", "--bind", "127.0.0.1", "--port", str(port), "gateway"],
                                   env=env, cwd=root, stdout=log, stderr=log)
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
            key_id = re.search(r"ID:\s*(\d+)", created.stdout)[1]
            login = Request(base + "/api/auth/login", data=json.dumps({"password": env["MOLTIS_PASSWORD"]}).encode(),
                            headers={"Content-Type": "application/json"})
            with urlopen(login, timeout=10) as response:
                cookie = response.headers["Set-Cookie"].split(";", 1)[0]
            revoke = Request(base + "/api/auth/api-keys/" + key_id, method="DELETE", headers={"Cookie": cookie})
            with urlopen(revoke, timeout=10) as response:
                if not json.load(response)["ok"]:
                    raise AssertionError("Disposable server failed to revoke test key")
            subprocess.run(client + ["revoked"], input=key[1] + "\n", text=True, check=True)
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
