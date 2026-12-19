#!/usr/bin/env python3
"""Tests testflight.sh retry handling with stand-ins for xcodebuild, xcodegen,
and python3 so they need no Xcode, signing identity, or network access."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SHEBANG = f"#!{sys.executable}\n"

XCODEGEN = SHEBANG + """import json, os, sys
with open(os.path.join(os.environ["STUB_STATE"], "calls"), "a") as calls:
    calls.write(json.dumps(["xcodegen", *sys.argv[1:]]) + "\\n")
"""

PYTHON_STUB = SHEBANG + """import json, os, sys
state = os.environ["STUB_STATE"]
args = sys.argv[1:]
with open(os.path.join(state, "calls"), "a") as calls:
    calls.write(json.dumps(["python3", *args]) + "\\n")
if args and args[0].endswith("next-build.py"):
    print("202612182300")
elif args and args[0].endswith("testflight_notes.py") and len(args) > 1 and args[1] == "compose":
    print("Added\\n- Test change\\n\\nSource: 0123456789ab")
"""

XCODEBUILD = SHEBANG + r"""import json, os, sys
from pathlib import Path

state = Path(os.environ["STUB_STATE"])
args = sys.argv[1:]
mode = "export" if "-exportArchive" in args else "archive"
with open(state / "calls", "a") as calls:
    calls.write(json.dumps(["xcodebuild", mode, *args]) + "\n")

if mode == "archive":
    target = Path(args[args.index("-archivePath") + 1])
    stale = target / "partial-from-failed-attempt"
    if stale.exists():
        sys.exit("stale archive was not cleaned before retry")
    counter = state / "archive-failures"
    limit = int(os.environ.get("STUB_ARCHIVE_FAILURES", "0"))
    failed = int(counter.read_text()) if counter.exists() else 0
    if failed < limit:
        counter.write_text(str(failed + 1))
        target.mkdir(parents=True, exist_ok=True)
        stale.write_text("partial")
        sys.exit("error: The network connection was lost.")
    target.mkdir(parents=True, exist_ok=True)
    (target / "Info.plist").write_text("archive")
else:
    target = Path(args[args.index("-exportPath") + 1])
    stale = target / "partial-from-failed-attempt"
    if stale.exists():
        sys.exit("stale export was not cleaned before retry")
    counter = state / "export-failures"
    limit = int(os.environ.get("STUB_EXPORT_FAILURES", "0"))
    failed = int(counter.read_text()) if counter.exists() else 0
    if failed < limit:
        counter.write_text(str(failed + 1))
        target.mkdir(parents=True, exist_ok=True)
        stale.write_text("partial")
        sys.exit("error: The network connection was lost.")
    target.mkdir(parents=True, exist_ok=True)
    (target / "Moltis.ipa").write_text("ipa")
"""


class TestFlightRetryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.state = root / "state"
        self.stubs = root / "bin"
        self.state.mkdir()
        self.stubs.mkdir()
        for name, script in (
            ("xcodegen", XCODEGEN),
            ("python3", PYTHON_STUB),
            ("xcodebuild", XCODEBUILD),
        ):
            path = self.stubs / name
            path.write_text(script)
            path.chmod(0o755)
        self.env = {
            "PATH": f"{self.stubs}:/usr/bin:/bin",
            "STUB_STATE": str(self.state),
            "XCODEBUILD": str(self.stubs / "xcodebuild"),
            "APPLE_TEAM_ID": "TEAM123",
            "ASC_KEY_ID": "KEY123",
            "ASC_ISSUER_ID": "ISSUER123",
            "ASC_KEY_P8": "-----BEGIN PRIVATE KEY-----\ndummy\n-----END PRIVATE KEY-----",
            "APPLE_RETRY_DELAY": "0",
        }

    def run_testflight(self, **extra_env):
        env = {**self.env, **extra_env}
        return subprocess.run(
            ["/bin/sh", str(HERE / "testflight.sh")],
            env=env,
            capture_output=True,
            text=True,
        )

    def calls(self):
        path = self.state / "calls"
        if not path.exists():
            return []
        return [json.loads(line) for line in path.read_text().splitlines()]

    def test_retries_xcodebuild_archive_and_cleans_partial_archive(self):
        result = self.run_testflight(STUB_ARCHIVE_FAILURES="2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("xcodebuild archive failed (attempt 1 of 3)", result.stderr)
        self.assertIn("xcodebuild archive failed (attempt 2 of 3)", result.stderr)
        archive_calls = [c for c in self.calls() if c[:2] == ["xcodebuild", "archive"]]
        export_calls = [c for c in self.calls() if c[:2] == ["xcodebuild", "export"]]
        self.assertEqual(len(archive_calls), 3)
        self.assertEqual(len(export_calls), 1)

    def test_retries_xcodebuild_export_and_cleans_partial_export(self):
        result = self.run_testflight(STUB_EXPORT_FAILURES="2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("xcodebuild -exportArchive failed (attempt 1 of 3)", result.stderr)
        self.assertIn("xcodebuild -exportArchive failed (attempt 2 of 3)", result.stderr)
        archive_calls = [c for c in self.calls() if c[:2] == ["xcodebuild", "archive"]]
        export_calls = [c for c in self.calls() if c[:2] == ["xcodebuild", "export"]]
        self.assertEqual(len(archive_calls), 1)
        self.assertEqual(len(export_calls), 3)

    def test_gives_up_when_archive_exhausts_retries(self):
        result = self.run_testflight(STUB_ARCHIVE_FAILURES="3")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("xcodebuild archive failed (attempt 2 of 3)", result.stderr)
        self.assertNotIn("attempt 3 of 3", result.stderr)
        export_calls = [c for c in self.calls() if c[:2] == ["xcodebuild", "export"]]
        self.assertEqual(export_calls, [])

    def test_gives_up_when_export_exhausts_retries(self):
        result = self.run_testflight(STUB_EXPORT_FAILURES="3")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("xcodebuild -exportArchive failed (attempt 2 of 3)", result.stderr)
        self.assertNotIn("attempt 3 of 3", result.stderr)
        publish_calls = [
            c for c in self.calls() if c[0] == "python3" and "publish" in c
        ]
        self.assertEqual(publish_calls, [])

    def test_rejects_invalid_retry_configuration(self):
        for overrides in (
            {"APPLE_RETRY_ATTEMPTS": "0"},
            {"APPLE_RETRY_ATTEMPTS": "many"},
            {"APPLE_RETRY_DELAY": "soon"},
        ):
            with self.subTest(overrides=overrides):
                result = self.run_testflight(**overrides)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.calls(), [])


if __name__ == "__main__":
    unittest.main()
