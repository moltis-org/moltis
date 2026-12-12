"""Run the iOS gateway integration suite against a disposable loopback Moltis."""
import argparse
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time
from urllib.error import URLError
from urllib.request import urlopen


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("simulator", help="UDID of a disposable iPhone simulator")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix="moltis-ios-") as directory:
        config = Path(directory, "config")
        config.mkdir()
        Path(config, "moltis.toml").write_text("[graphql]\nenabled = true\n")
        command = ["moltis", "--config-dir", str(config), "--data-dir", directory]
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = str(listener.getsockname()[1])
        # Keep provider credentials and user configuration out of the test daemon.
        daemon_env = {"PATH": os.environ["PATH"], "TMPDIR": directory}
        daemon = subprocess.Popen(
            [*command, "--bind", "127.0.0.1", "--port", port, "--no-tls", "gateway"],
            env=daemon_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        try:
            for _ in range(150):
                if daemon.poll() is not None:
                    raise RuntimeError("Disposable gateway exited during startup")
                try:
                    with urlopen(f"http://127.0.0.1:{port}/api/auth/status", timeout=1):
                        break
                except URLError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("Disposable gateway did not become reachable")
            output = subprocess.check_output(
                [*command, "auth", "create-api-key", "--label", "iOS test",
                 "--scopes", "operator.read,operator.write,operator.approvals"],
                env=daemon_env, text=True,
            )
            token = re.search(r"^\s*(mk_\S+)\s*$", output, re.MULTILINE)
            if not token:
                raise RuntimeError("Could not create disposable API key")
            subprocess.run(
                ["xcodebuild", "-quiet", "-project", "apps/ios/Moltis.xcodeproj",
                 "-scheme", "MoltisGateway", "-destination", "id=" + args.simulator,
                 "-derivedDataPath", "apps/ios/.derivedData-local-validate",
                 "-parallel-testing-enabled", "NO", "test"],
                check=True, cwd=root, env={
                    **os.environ, "TEST_RUNNER_MOLTIS_TEST_PORT": port,
                    "TEST_RUNNER_MOLTIS_TEST_TOKEN": token.group(1),
                },
            )
        finally:
            daemon.terminate()
            try:
                daemon.wait(timeout=5)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()


if __name__ == "__main__":
    main()
