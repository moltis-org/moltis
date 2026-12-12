"""Process-level tests for the signed helper. Pass its path as the sole argument."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest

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
        parent = subprocess.run(
            [sys.executable, "-c",
             "import subprocess,sys; print(subprocess.Popen(sys.argv[1:], "
             "stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, "
             "stderr=subprocess.DEVNULL, start_new_session=True).pid)", *args],
            text=True, capture_output=True, check=True, timeout=5, env=self.env,
        )
        pid = int(parent.stdout)
        def terminate():
            try:
                os.kill(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        self.addCleanup(terminate)
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            ready = self.client("status", check=False)
            if ready.returncode == 0:
                return json.loads(ready.stdout)
            time.sleep(0.02)
        self.fail(f"supervisor did not answer: {ready.stderr}")

    def test_client_exit_and_duplicate_owner(self):
        first = self.launch()
        self.assertEqual(first["phase"], "stopped")
        self.assertFalse(first["installed"])
        self.assertFalse(first["setupOpen"])
        self.assertFalse(first["installerAttached"])
        duplicate = subprocess.run(
            [HELPER, "serve", self.root, "4", "8192", "64"],
            capture_output=True, text=True, timeout=3,
        )
        self.assertNotEqual(duplicate.returncode, 0)
        self.assertIn("already supervised", duplicate.stderr)
        self.assertEqual(json.loads(self.client("status").stdout), first)
        for command in ["boot", "install", "shutdown", "poweroff", "unknown"]:
            result = self.client(command, check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertTrue(json.loads(result.stdout)["requestError"])
        self.assertEqual(json.loads(self.client("status").stdout), first)

    def test_invalid_restore_image_allows_retry(self):
        image = self.root / "invalid.ipsw"
        image.write_bytes(b"invalid")
        self.launch(image)
        for _ in range(2):
            response = self.client("install")
            self.assertEqual(json.loads(response.stdout)["phase"], "installing")
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                state = json.loads(self.client("status").stdout)
                if state["phase"] == "failed":
                    break
                time.sleep(0.02)
            self.assertEqual(state["phase"], "failed")
            self.assertTrue(state["lastError"])
            self.assertFalse(state["installed"])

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
