"""Run native grant, attachment, notification and revocation checks on a disposable iOS simulator."""

import argparse
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.error import URLError
from urllib.request import urlopen

from ios_pairing_evidence import (
    TEST,
    acceptance,
    digest,
    pinned_launcher,
    verify_daemon,
    verify_image,
)


def parse_args(root):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "simulator", nargs="?", help="UDID of a booted disposable iPhone simulator"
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
    parser.add_argument("--model", type=Path, help="Local GGUF for llama-server")
    parser.add_argument(
        "--moltis",
        type=Path,
        required=True,
        help="Explicit gateway executable, never selected from PATH",
    )
    parser.add_argument(
        "--dmg",
        type=Path,
        help="Compare the selected gateway with this read-only desktop image",
    )
    parser.add_argument("--dmg-sha256")
    parser.add_argument(
        "--moltis-sha256", help="Expected SHA-256 from the mounted gateway"
    )
    parser.add_argument("--probe-sha256")
    parser.add_argument("--relay-revision", help="Pinned relay fixture commit")
    parser.add_argument(
        "--verify-only",
        action="store_true",
        help="Verify package and probe without starting a simulator, model or gateway",
    )
    parser.add_argument(
        "--hosted",
        action="store_true",
        help="Use the San Francisco relay instead of loopback",
    )
    args = parser.parse_args()
    pins = (
        args.dmg,
        args.dmg_sha256,
        args.moltis_sha256,
        args.probe_sha256,
        args.relay_revision,
    )
    packaged = any(value is not None for value in pins) or args.verify_only
    if packaged and not (all(pins) and args.built_probe):
        parser.error(
            "Packaged runs require --dmg, --dmg-sha256, --moltis-sha256, --built-probe, --probe-sha256 and --relay-revision"
        )
    if not args.verify_only and not (args.simulator and args.model):
        parser.error("Supply a booted iPhone simulator and --model")
    return args


def run_fixture(command, root, home):
    # Relay diagnostics can contain temporary credentials or transcripts.
    # Keep only evidence recognized by this runner, even on a test failure.
    env = {
        key: os.environ[key]
        for key in ("HOME", "PATH", "LANG", "USER", "LOGNAME", "DEVELOPER_DIR")
        if key in os.environ
    }
    env["TMPDIR"] = str(home)
    with subprocess.Popen(
        command,
        cwd=root,
        env=env,
        start_new_session=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    ) as process:
        try:
            _, diagnostics = process.communicate(timeout=195)
        except (subprocess.TimeoutExpired, KeyboardInterrupt):
            # Terminate only this run's fixture, gateway, probe and XCTest launcher.
            os.killpg(process.pid, signal.SIGTERM)
            raise
        if process.returncode:
            for operation in ("/confirm", "/restart", "/revoke"):
                if f"Client did not request {operation}".encode() in diagnostics:
                    raise ValueError(f"Native test stopped before {operation}")
            raise ValueError("Relay lifecycle or native XCTest failed")
        return diagnostics


def run(args, root, home):
    gateway = args.moltis.resolve()
    evidence = {"gateway_sha256": verify_daemon(gateway, args.moltis_sha256)}
    launcher = args.relay_checkout.resolve() / "scripts/relay-smoke/run.py"
    if args.dmg:
        evidence["probe_sha256"] = digest(
            args.built_probe, "relay probe", args.probe_sha256
        )
        if not os.access(args.built_probe, os.X_OK):
            raise ValueError("Relay probe is not executable")
        evidence["relay_revision"] = pinned_launcher(
            args.relay_checkout, args.relay_revision, home
        )
        launcher = home / "run.py"
        evidence["dmg_sha256"] = verify_image(
            args.dmg.resolve(), args.dmg_sha256, evidence["gateway_sha256"]
        )
        if args.verify_only:
            return {**evidence, "result": "artifacts verified only"}
    inference = shutil.which("llama-server")
    if not launcher.is_file() or not inference or not args.model.is_file():
        raise ValueError("Need relay-smoke, llama-server and a local GGUF")
    bundle = home / "native.xcresult"
    devices = json.loads(
        subprocess.check_output(["xcrun", "simctl", "list", "devices", "--json"])
    )["devices"]
    if not any(
        device["udid"] == args.simulator and device["state"] == "Booted"
        for runtime, entries in devices.items()
        if ".iOS-" in runtime
        for device in entries
        if ".iPhone-" in device.get("deviceTypeIdentifier", "")
    ):
        raise ValueError("Expected a booted iPhone simulator")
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
        "-resultBundlePath",
        bundle,
        f"-only-testing:MoltisGatewayTests/{TEST}",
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
        gateway,
        "--model-port",
        port,
        "--client",
        *client,
    ]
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
                raise ValueError("Local llama-server exited before it was ready")
            try:
                with urlopen(f"http://127.0.0.1:{port}/health", timeout=1):
                    break
            except URLError:
                time.sleep(0.25)
        else:
            raise ValueError("Local llama-server did not become ready")
        diagnostics = run_fixture(command, root, home)
        verify_daemon(gateway, evidence["gateway_sha256"])
        if args.dmg:
            digest(args.built_probe, "relay probe", evidence["probe_sha256"])
        return {
            **evidence,
            **acceptance(bundle, args.simulator, args.hosted, diagnostics),
        }
    finally:
        model.terminate()
        try:
            model.wait(timeout=5)
        except subprocess.TimeoutExpired:
            model.kill()
            model.wait()


def main():
    root = Path(__file__).resolve().parents[1]
    args = parse_args(root)
    try:
        with tempfile.TemporaryDirectory(prefix="ios-pair-", dir="/tmp") as home:
            report = run(args, root, Path(home))
    except subprocess.TimeoutExpired:
        sys.exit("Relay fixture exceeded the 195-second budget")
    except (
        OSError,
        subprocess.SubprocessError,
        KeyError,
        json.JSONDecodeError,
        RuntimeError,
        TypeError,
    ):
        sys.exit(
            "Pairing check failed during artifact verification, startup or result inspection"
        )
    except ValueError as error:
        sys.exit(str(error))
    print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
