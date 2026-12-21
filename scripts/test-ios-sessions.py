"""Run the iOS gateway integration suite against a disposable loopback Moltis."""

import argparse
import os
import re
import signal
import socket
import subprocess
import tempfile
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from threading import Thread
from urllib.error import URLError
from urllib.request import urlopen

from ios_pairing_evidence import (
    failure_locations,
    gateway_client,
    simulator_evidence,
    test_results,
)

TEST = "GatewayTests/testSavedHostRestoresSessionOverNewSocket"
IDENTITY_TEST = "GatewayTests/testIdentitySaveAfterTimeout"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("simulator", help="UDID of a disposable iPhone simulator")
    parser.add_argument("--identity-save", action="store_true", help="Exercise onboarding timeout and retry")
    args = parser.parse_args()
    test = IDENTITY_TEST if args.identity_save else TEST
    root = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix="moltis-ios-") as directory:
        bundle = Path(directory, "session.xcresult")
        client = gateway_client(args.simulator, bundle, test)
        config = Path(directory, "config")
        config.mkdir()
        Path(config, "moltis.toml").write_text(
            '[graphql]\nenabled = true\n[tools.exec]\napproval_mode = "always"\n'
            '[tools.exec.sandbox]\nmode = "off"\nnetwork = "blocked"\n'
        )
        command = [
            "/usr/bin/sandbox-exec",
            "-p",
            (
                "(version 1)(allow default)(deny network-outbound)"
                '(allow network-outbound (remote ip "localhost:*"))'
                '(deny mach-lookup (global-name "com.apple.securityd"))'
            ),
            "moltis",
            "--config-dir",
            str(config),
            "--data-dir",
            directory,
        ]
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = str(listener.getsockname()[1])
        # Keep provider credentials and user configuration out of the test daemon.
        daemon_env = {
            "HOME": directory,
            "PATH": os.environ["PATH"],
            "TMPDIR": directory,
        }

        def start_gateway():
            return subprocess.Popen(
                [
                    *command,
                    "--bind",
                    "127.0.0.1",
                    "--port",
                    port,
                    "--no-tls",
                    "gateway",
                ],
                cwd=directory,
                env=daemon_env,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )

        def wait_until_ready():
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

        daemon = start_gateway()
        try:
            wait_until_ready()
            output = subprocess.check_output(
                [
                    *command,
                    "auth",
                    "create-api-key",
                    "--label",
                    "iOS test",
                    "--scopes",
                    "operator.read,operator.write,operator.approvals",
                ],
                env=daemon_env,
                cwd=directory,
                text=True,
                stderr=subprocess.PIPE,
            )
            token = re.search(r"^\s*(mk_\S+)\s*$", output, re.MULTILINE)
            if not token:
                raise RuntimeError("Could not create disposable API key")

            class RestartGateway(BaseHTTPRequestHandler):
                def do_POST(self):
                    nonlocal daemon
                    if args.identity_save and self.path in ("/pause", "/resume"):
                        daemon.send_signal(signal.SIGSTOP if self.path == "/pause" else signal.SIGCONT)
                        self.send_response(204)
                        self.end_headers()
                        return
                    if args.identity_save or self.path != "/restart":
                        self.send_error(404)
                        return
                    daemon.terminate()
                    daemon.wait(timeout=5)
                    daemon = start_gateway()
                    wait_until_ready()
                    self.send_response(204)
                    self.end_headers()

                def log_message(self, *_args):
                    pass

            with HTTPServer(("127.0.0.1", 0), RestartGateway) as control:
                thread = Thread(target=control.serve_forever, daemon=True)
                thread.start()
                try:
                    run = subprocess.run(
                        client,
                        check=False,
                        cwd=root,
                        capture_output=True,
                        env={
                            **os.environ,
                            "TEST_RUNNER_MOLTIS_TEST_PORT": port,
                            "TEST_RUNNER_MOLTIS_TEST_TOKEN": token.group(1),
                            "TEST_RUNNER_MOLTIS_RESTART_PORT": str(control.server_port),
                        },
                    )
                    if run.returncode:
                        raise RuntimeError(
                            "Gateway XCTest failed" + failure_locations(bundle)
                        )
                    simulator_evidence(test_results(bundle), args.simulator, test)
                    print("PASS", test)
                finally:
                    control.shutdown()
                    thread.join()
        finally:
            if args.identity_save:
                daemon.send_signal(signal.SIGCONT)
            daemon.terminate()
            try:
                daemon.wait(timeout=5)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()


if __name__ == "__main__":
    main()
