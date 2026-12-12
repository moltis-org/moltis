"""Run with HELPER and a shut-down Sheprd macOS base image after reserving a host slot."""

from contextlib import contextmanager
import ctypes
import json
from pathlib import Path
import struct
import subprocess
import sys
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
    helper, base = map(lambda arg: Path(arg).resolve(), sys.argv[1:])
    with cloned_guest(base) as (root, disk):
        create_id = """
import Foundation
import Virtualization
try VZMacMachineIdentifier().dataRepresentation.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
"""
        subprocess.run(
            ["xcrun", "swift", "-e", create_id, disk / "identity.bin"],
            check=True, timeout=60,
        )

        def status(command="status", check=True):
            result = subprocess.run([helper, command, root], capture_output=True,
                                    check=check, text=True, timeout=5)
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

        process = subprocess.Popen([helper, "serve", root, "4", "8192", "64"])
        try:
            wait_for("stopped", 5)
            first = status("boot")
            running = wait_for("running", 45)
            assert running["bootID"] == first["bootID"]
            assert running["supervisorID"] == first["supervisorID"]
            print("Fresh client reattached", running, flush=True)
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
            print(f"Stopped via {stop_method}; peak exclusive guest data {peak_usage} bytes", flush=True)
        finally:
            process.terminate()
            process.wait(timeout=10)
