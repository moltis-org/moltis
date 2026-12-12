"""Run native grant, attachment, notification and revocation checks on a disposable iOS simulator."""

import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.error import URLError
from urllib.request import urlopen


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "simulator", help="UDID of a booted disposable iPhone simulator"
    )
    parser.add_argument("--relay-checkout", type=Path, default=root)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument(
        "--built-probe", type=Path, help="Trusted probe built by relay-smoke"
    )
    source.add_argument(
        "--sheprd",
        type=Path,
        help="Reference checkout for building the isolated relay probe",
    )
    parser.add_argument(
        "--model", type=Path, required=True, help="Local GGUF for llama-server"
    )
    parser.add_argument("--moltis", default="moltis", help="Moltis gateway executable")
    parser.add_argument(
        "--hosted",
        action="store_true",
        help="Use the San Francisco relay instead of loopback",
    )
    args = parser.parse_args()
    launcher = args.relay_checkout.resolve() / "scripts/relay-smoke/run.py"
    inference = shutil.which("llama-server")
    moltis = shutil.which(args.moltis)
    if (
        not launcher.is_file()
        or not moltis
        or not inference
        or not args.model.is_file()
    ):
        parser.error(
            "Need the relay-smoke launcher, Moltis, llama-server and a local GGUF"
        )
    devices = json.loads(
        subprocess.check_output(["xcrun", "simctl", "list", "devices", "--json"])
    )["devices"]
    if not any(
        device["udid"] == args.simulator and device["state"] == "Booted"
        for runtime in devices.values()
        for device in runtime
    ):
        parser.error(
            "Boot the disposable simulator with xcrun simctl bootstatus UDID -b"
        )
    client = [
        "xcodebuild",
        "-quiet",
        "-project",
        "apps/ios/Moltis.xcodeproj",
        "-scheme",
        "MoltisGateway",
        "-destination",
        "id=" + args.simulator,
        "-derivedDataPath",
        "apps/ios/.derivedData-local-validate",
        "-parallel-testing-enabled",
        "NO",
        "-only-testing:MoltisGatewayTests/PairedRelayTests",
        "test",
    ]
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = str(listener.getsockname()[1])
    options = (
        ["--built-probe", args.built_probe.resolve()]
        if args.built_probe
        else ["--sheprd", args.sheprd.resolve()]
    )
    if args.hosted:
        options.append("--hosted")
    command = [
        sys.executable,
        "-B",
        launcher,
        *options,
        "--pairing-only",
        "--confirm-on-client",
        "--moltis",
        Path(moltis).resolve(),
        "--model-port",
        port,
        "--client",
        *client,
    ]
    with tempfile.TemporaryDirectory(prefix="moltis-ios-pairing-") as home:
        model = subprocess.Popen(
            [
                inference,
                "--host",
                "127.0.0.1",
                "--port",
                port,
                "-m",
                args.model.resolve(),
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
            cwd=home,
            env={"HOME": home, "PATH": os.defpath},
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                if model.poll() is not None:
                    raise RuntimeError("Local llama-server exited before it was ready")
                try:
                    with urlopen(f"http://127.0.0.1:{port}/health", timeout=1):
                        break
                except URLError:
                    time.sleep(0.25)
            else:
                raise RuntimeError("Local llama-server did not become ready")
            subprocess.run(command, check=True, cwd=root)
        finally:
            model.terminate()
            try:
                model.wait(timeout=5)
            except subprocess.TimeoutExpired:
                model.kill()
                model.wait()


if __name__ == "__main__":
    main()
