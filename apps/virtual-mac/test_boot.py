"""Run with HELPER and a shut-down Sheprd macOS base image after reserving a host slot."""

import argparse
import base64
from contextlib import ExitStack, contextmanager
import ctypes
import fcntl
import os
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import time

libc = ctypes.CDLL(None, use_errno=True)


def clone(source, destination):
    # clonefile fails across volumes. A fallback copy could consume tens of GiB.
    if libc.clonefile(bytes(source), bytes(destination), 0):
        raise OSError(ctypes.get_errno(), f"Cannot APFS-clone {source}")


def private_bytes(path):
    # Darwin getattrlist with ATTR_CMNEXT_PRIVATESIZE and FSOPT_ATTR_CMN_EXTENDED.
    attributes = struct.pack("=HHIIIII", 5, 0, 0, 0, 0, 0, 8)
    result = ctypes.create_string_buffer(12)
    if libc.getattrlist(bytes(path), attributes, result, len(result), 0x20):
        raise OSError(ctypes.get_errno(), f"Cannot measure exclusive size of {path}")
    length, size = struct.unpack("=Iq", result.raw)
    if length != 12 or size < 0:
        raise ValueError("Invalid exclusive size reported by filesystem")
    return size


@contextmanager
def cloned_guest(base):
    # The shell's working directory and TMPDIR may both be on other volumes.
    with tempfile.TemporaryDirectory(dir=base.parent) as directory:
        root = Path(directory).resolve()
        disk = root / "guest"
        disk.mkdir()
        for name in ("hardware.bin", "auxiliary.bin", "disk.img"):
            clone(base / name, disk / name)
        yield root, disk


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Hardware assertions require Python without optimization")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    parser.add_argument("base", type=Path)
    parser.add_argument("--require-agent", action="store_true", help="wait for the agent and test guest input")
    parser.add_argument("--require-preview", action="store_true", help="require guest agent and private Watch previews")
    parser.add_argument("--browser-proof", type=Path, metavar="NEW_DIRECTORY",
                        help="exercise Safari, takeover and Preview, saving guest screenshots")
    parser.add_argument("--fixture-host", default="192.168.64.1", help="host IPv4 address on the VM NAT bridge")
    args = parser.parse_args()
    if args.require_preview:
        args.require_agent = True
    if args.browser_proof:
        from Smoke.browser import browser_proof

        args.require_agent = True
        args.browser_proof.mkdir(mode=0o700)
    helper, base = args.helper.resolve(), args.base.resolve()
    with cloned_guest(base) as (root, disk), ExitStack() as resources:
        create_id = """
import Foundation
import Virtualization
try VZMacMachineIdentifier().dataRepresentation.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
"""
        subprocess.run(
            ["xcrun", "swift", "-e", create_id, disk / "identity.bin"],
            check=True, timeout=60,
        )

        def status(command="status", check=True, session="clone-smoke", **params):
            body = json.dumps(dict(session=session, action=command, **params))
            result = subprocess.run([helper, "rpc", root], input=body, capture_output=True,
                                    check=check, text=True, timeout=18)
            return json.loads(result.stdout) if result.stdout else None

        peak_usage = 0

        def wait_for(phase, timeout):
            global peak_usage
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                used = sum(private_bytes(file) for file in disk.iterdir())
                peak_usage = max(used, peak_usage)
                if used > 4 * 1024**3:
                    raise RuntimeError(f"Guest exceeded COW budget: {used} bytes")
                state = status(check=False)
                if state and state["phase"] == phase:
                    return state
                if state and state["phase"] in ("failed", "waitingForMacSlot"):
                    raise RuntimeError(state)
                time.sleep(0.25)
            raise TimeoutError(f"Guest did not reach {phase}: {state}")

        env = dict(os.environ, MOLTIS_GUEST_SESSION="clone-smoke", MOLTIS_GUEST_DATA_DIR=str(root))
        process = subprocess.Popen([helper, "serve", root, "4", "8192", "64"], env=env)
        try:
            wait_for("stopped", 5)
            first = status("boot")
            running = wait_for("running", 45)
            assert running["bootID"] == first["bootID"]
            assert running["supervisorID"] == first["supervisorID"]
            assert running["leaseID"] == first["leaseID"]
            lease = root / "guest-capacity" / (running["leaseID"] + ".lease")
            # Status preflight may unlink a released lease. Check the same
            # inode before and after shutdown even if its name disappears.
            handle = resources.enter_context(lease.open("rb"))
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                pass
            else:
                raise AssertionError("Lease was released while guest was running")
            assert status(session="another-session", check=False)["requestError"]
            deadline = time.monotonic() + (90 if args.require_agent else 0)
            while True:
                wait_for("running", 3)
                probe = status("observe", input={"op": "hello"}, check=False)
                if probe and probe.get("ok"):
                    assert probe["version"] == 1
                    break
                if time.monotonic() >= deadline:
                    if args.require_agent:
                        raise RuntimeError(f"Guest agent unavailable: {probe}")
                    break
                time.sleep(1)
            print("Guest agent probe:", probe, flush=True)
            if args.require_preview:
                assert probe.get("preview") and probe.get("screen_recording")
                assert running.get("watchFrames") and running.get("privateConsole")
                frame = status("preview", generation=running["generation"])
                assert frame["ok"] and (frame["width"], frame["height"]) == (probe["width"], probe["height"])
                jpeg = base64.b64decode(frame["jpeg"], validate=True)
                assert 4 <= len(jpeg) <= 4 << 20 and jpeg.startswith(b"\xff\xd8") and jpeg.endswith(b"\xff\xd9")
                del jpeg, frame
            human = status("takeControl", generation=running["generation"])
            assert human["owner"] == "human"
            assert human["generation"] != running["generation"]
            key = {"op": "key", "key": "shift"}
            assert status("agentInput", generation=running["generation"], input=key, check=False)["requestError"]
            if args.require_agent:
                # Escape is sent inside the disposable VM, through the real guest agent.
                press = {"op": "key", "key": "escape"}
                assert status("humanInput", generation=human["generation"], input=press)["ok"]
            resumed = status("returnControl", generation=human["generation"])
            assert resumed["owner"] == "agent" and resumed["leaseID"] == running["leaseID"]
            assert status("humanInput", generation=human["generation"], input=key, check=False)["requestError"]
            assert resumed["bootID"] == running["bootID"]
            if args.require_preview:
                for old in (running, human):
                    assert status("preview", generation=old["generation"], check=False)["requestError"]
                assert status("preview", generation=resumed["generation"])["ok"]
            if args.require_agent:
                assert status("agentInput", generation=resumed["generation"], input=press)["ok"]
            print("Fresh client reattached; tested exclusive lease and takeover", running, flush=True)
            if args.browser_proof:
                browser_proof(status, resumed, args.fixture_host, args.browser_proof, root)
                wait_for("running", 3)
            # Give the guest time to reach the OS and accept an ACPI power request.
            deadline = time.monotonic() + 90
            while True:
                wait_for("running", 3)
                request = status("shutdown", check=False)
                if request and request["phase"] == "stopping":
                    break
                if time.monotonic() >= deadline:
                    raise TimeoutError(f"Guest refused shutdown: {request}")
                time.sleep(1)
            try:
                wait_for("stopped", 30)
                stop_method = "guest shutdown"
            except TimeoutError:
                # Only for this disposable clone. A real session keeps waiting
                # until the user explicitly chooses poweroff.
                status("poweroff")
                wait_for("stopped", 30)
                stop_method = "explicit poweroff"
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            assert "leaseID" not in status()
            print(f"Stopped via {stop_method}; peak exclusive guest data {peak_usage} bytes", flush=True)
        finally:
            process.terminate()
            process.wait(timeout=10)
