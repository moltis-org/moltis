"""Exercise failed startup with real child processes and a closed loopback port."""

import os
import pathlib
import socket
import stat
import sys
import tempfile
import unittest

from run import serve


class StartupTests(unittest.TestCase):
    def failed_start(self, name, program, attempts):
        with tempfile.TemporaryDirectory() as tmp, socket.socket() as reserved:
            root = pathlib.Path(tmp)
            reserved.bind(("127.0.0.1", 0))
            health = f"http://127.0.0.1:{reserved.getsockname()[1]}/health"
            with (
                self.assertRaises(RuntimeError) as failure,
                serve(
                    [sys.executable, "-I", "-S", "-c", program],
                    {"PATH": os.defpath, "HOME": tmp},
                    root / name,
                    root,
                    health,
                    readiness_attempts=attempts,
                ),
            ):
                self.fail("unexpected readiness")

        # The launcher has already deleted the service's original home.
        reason, saved = str(failure.exception).split(". Private startup log saved at ")
        path = pathlib.Path(saved)
        self.addCleanup(path.unlink, missing_ok=True)
        self.assertFalse(root.exists())
        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        self.assertNotIn("private diagnostic", str(failure.exception))
        return reason, path.read_text()

    def test_exit_keeps_private_stderr_after_cleanup(self):
        reason, log = self.failed_start(
            "gateway.log",
            "import sys; print('private diagnostic', file=sys.stderr); sys.exit(7)",
            20,
        )
        self.assertEqual(reason, "gateway.log exited with status 7")
        self.assertEqual(log.strip(), "private diagnostic")

    def test_timeout_reports_last_probe_and_keeps_log(self):
        reason, log = self.failed_start(
            "model.log",
            "import time; print('private diagnostic', flush=True); time.sleep(30)",
            4,
        )
        self.assertEqual(reason, "model.log readiness timed out (URLError)")
        self.assertEqual(log.strip(), "private diagnostic")
