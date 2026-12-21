"""Process-level tests for the signed helper. Pass its path as the sole argument."""

import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest

# SwiftPM treats Python bytecode beside the Swift sources as an unhandled file.
sys.dont_write_bytecode = True

HELPER = str(Path(sys.argv.pop(1)).resolve())


class SupervisorTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.env = dict(os.environ, MOLTIS_GUEST_DATA_DIR=str(self.root))

    def client(self, command, *, check=True):
        return subprocess.run(
            [HELPER, command, self.root], capture_output=True, text=True,
            # Allow the helper's own 15-second IPC deadline to report the error.
            check=check, timeout=18,
        )

    def launch(self, *options):
        # A short-lived parent starts the helper and then exits. In particular,
        # the second client cannot depend on any descriptors from the first.
        args = [HELPER, "serve", self.root, "4", "8192", "64", *options]
        launch_child = """
import subprocess
import sys
print(subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, start_new_session=True).pid)
"""
        parent = subprocess.run(
            [sys.executable, "-c", launch_child, *args],
            text=True, capture_output=True, check=True, timeout=5, env=self.env,
        )
        pid = int(parent.stdout)
        def terminate():
            try:
                os.kill(pid, signal.SIGTERM)
            except ProcessLookupError:
                return  # Already exited before teardown.
        self.addCleanup(terminate)
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            ready = self.client("status", check=False)
            if ready.returncode == 0:
                return json.loads(ready.stdout)
            time.sleep(0.02)
        raise AssertionError(f"supervisor did not answer: {ready.stderr}")

    def test_partial_request_does_not_block_power_commands(self):
        self.launch()
        with socket.socket(socket.AF_UNIX) as partial:
            partial.settimeout(4)
            partial.connect(str(self.root / "supervisor.sock"))
            partial.sendall(b"shut")
            result = self.client("shutdown", check=False)
            self.assertIn("not running", json.loads(result.stdout)["requestError"])
            # The first client must still be connected when the second replies.
            partial.sendall(b"d")
            self.assertEqual(partial.recv(1), b"")

    def test_clone_is_private_and_beside_base(self):
        from test_boot import cloned_guest

        base = self.root / "base"
        base.mkdir()
        for name in ("hardware.bin", "auxiliary.bin", "disk.img"):
            (base / name).write_bytes(b"base")
        with cloned_guest(base) as (root, disk):
            self.assertEqual(root.parent, base.parent)
            self.assertEqual(root.stat().st_mode & 0o777, 0o700)
            self.assertEqual((disk / "disk.img").read_bytes(), b"base")
            (disk / "disk.img").write_bytes(b"changed")
            self.assertEqual((base / "disk.img").read_bytes(), b"base")
        self.assertFalse(root.exists())

    def test_client_exit_and_duplicate_owner(self):
        first = self.launch()
        self.assertEqual(first["phase"], "stopped")
        self.assertFalse(first["installed"])
        self.assertFalse(first["setupOpen"])
        self.assertTrue(first["privateConsole"])
        self.assertTrue(first["watchFrames"])
        self.assertFalse(first["installerAttached"])
        duplicate = subprocess.run(
            [HELPER, "serve", self.root, "4", "8192", "64"],
            capture_output=True, text=True, timeout=3,
        )
        self.assertNotEqual(duplicate.returncode, 0)
        self.assertIn("already supervised", duplicate.stderr)
        self.assertEqual(json.loads(self.client("status").stdout)["supervisorID"], first["supervisorID"])
        for command in ["boot", "install", "shutdown", "poweroff", "unknown", "console", "preview"]:
            result = self.client(command, check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertTrue(json.loads(result.stdout)["requestError"])
        final = json.loads(self.client("status").stdout)
        for key in ("phase", "installed", "setupOpen", "installerAttached", "supervisorID", "restoreReady"):
            self.assertEqual(final[key], first[key])

    def probe(self, directory, image):
        result = subprocess.run(
            [HELPER, "preflight", directory, "4", "8192", "64", image],
            capture_output=True, text=True, check=True, timeout=14,
            env=dict(self.env, MOLTIS_GUEST_SESSION="test-session"),
        )
        status = json.loads(result.stdout)
        self.assertNotIn(str(self.root), result.stdout)
        self.assertEqual(status["phase"], "stopped")
        self.assertFalse(status["setupOpen"])
        self.assertFalse(status["restoreReady"])
        self.assertIs(status["inputUncertain"], False)
        for key in ("leaseID", "bootID", "supervisorID"):
            self.assertNotIn(key, status)
        self.assertFalse((directory / "supervisor.sock").exists())
        self.assertFalse((directory / "supervisor.lock").exists())
        self.assertFalse(list((self.root / "guest-capacity").glob("*.lease")))
        return status

    def test_preflight_before_first_start_and_after_install(self):
        directory = self.root / "virtual-mac" / "session"
        image = directory.parent / "restore.ipsw"
        status = self.probe(directory, image)
        self.assertFalse(status["installed"])
        self.assertFalse(directory.parent.exists())
        self.assertIn("Stage", status["restoreError"])
        disk = status["diskReadiness"]
        self.assertEqual(disk["guestBytes"], 32 << 30)
        self.assertEqual(disk["stagingBytes"], 10 << 30)
        self.assertEqual(disk["restoreBytes"], 0)
        self.assertEqual(disk["requiredBytes"], 42 << 30)
        self.assertEqual(disk["ready"], disk["availableBytes"] >= disk["requiredBytes"])

        directory.mkdir(mode=0o700, parents=True)
        image.write_bytes(b"invalid")
        self.assertIn("compatible", self.probe(directory, image)["restoreError"])
        link = directory.parent / "link.ipsw"
        link.symlink_to(image)
        self.assertIn("Stage", self.probe(directory, link)["restoreError"])
        (directory / "guest").mkdir()
        status = self.probe(directory, image)
        self.assertTrue(status["installed"])
        self.assertNotIn("restoreError", status)
        self.assertEqual(status["diskReadiness"]["requiredBytes"], 4 << 30)

    def test_invalid_restore_image_allows_retry(self):
        # Image rejection must precede host admission, even on small CI runners.
        self.env["MOLTIS_GUEST_HEADROOM_MIB"] = str(1 << 30)
        image = self.root / "invalid.ipsw"
        image.write_bytes(b"invalid")
        status = self.launch(image)
        self.assertFalse(status["restoreReady"])
        self.assertIn("compatible", status["restoreError"])
        for _ in range(2):
            response = self.client("install", check=False)
            self.assertNotEqual(response.returncode, 0)
            state = json.loads(response.stdout)
            self.assertEqual(state["phase"], "stopped")
            self.assertIn("compatible", state["requestError"])
            self.assertFalse(state["installed"])
            self.assertFalse((self.root / "guest.installing").exists())
            self.assertFalse(list((self.root / "guest-capacity").glob("*.lease")))
        image.unlink()
        self.assertIn("Stage", json.loads(self.client("status").stdout)["restoreError"])

    def test_managed_session_is_exclusive(self):
        self.env["MOLTIS_GUEST_SESSION"] = "first"
        server = subprocess.Popen([HELPER, "serve", self.root, "2", "512", "64"], env=self.env)
        self.addCleanup(server.wait, 5)
        self.addCleanup(server.terminate)
        def rpc(session, action, **fields):
            return subprocess.run([HELPER, "rpc", self.root], capture_output=True, text=True, timeout=5,
                                  input=json.dumps({"session": session, "action": action, **fields}))
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            if rpc("first", "status").returncode == 0:
                break
            time.sleep(0.02)
        self.assertEqual(json.loads(rpc("first", "status").stdout)["phase"], "stopped")
        for session, action in [("other", "status"), ("other", "install"), ("first", "takeControl")]:
            self.assertNotEqual(rpc(session, action).returncode, 0)
        for action in ("cancelInstall", "shutdown", "poweroff"):
            stale = rpc("first", action, generation="00000000-0000-0000-0000-000000000001")
            self.assertNotEqual(stale.returncode, 0)
            self.assertEqual(json.loads(stale.stdout)["requestError"], "Stale guest control generation")
        for op in ("hello", "screenshot", "click", "type", "key"):
            result = rpc("first", "agentTool", input={"op": op})
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(json.loads(result.stdout)["requestError"], "Session guest unavailable")
        for session in ("first", "other"):
            setup = subprocess.run([HELPER, "setup", self.root, session],
                                   capture_output=True, text=True, timeout=5)
            self.assertNotEqual(setup.returncode, 0)
            self.assertIn("requestError", json.loads(setup.stdout))
        self.assertFalse(json.loads(rpc("first", "status").stdout)["setupOpen"])
        self.assertNotEqual(self.client("status", check=False).returncode, 0)
        self.assertEqual(list((self.root / "guest-capacity").glob("*.lease")), [])

    def test_insecure_directory(self):
        self.root.chmod(0o755)
        result = self.client("status", check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("private to the current user", result.stderr)


if __name__ == "__main__":
    unittest.main()
