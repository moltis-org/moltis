"""Unit coverage for the acceptance runner's artifact and evidence boundaries."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from ios_pairing_evidence import (
    RESTRICTED_TEST,
    TEST,
    digest,
    restricted_report,
    simulator_evidence,
    simulator_report,
    verify_daemon,
    verify_transport,
)


class ArtifactTests(unittest.TestCase):
    def test_scoped_fixture_rejects_external_and_packaged_options(self):
        script = Path(__file__).with_name("test-ios-pairing.py")
        for flags in (
            ["--hosted"],
            ["--model", "dummy"],
            ["--moltis", "dummy"],
            ["--verify-only"],
            ["--dmg", "dummy"],
            ["--relay-revision", "abc"],
        ):
            with self.subTest(flags=flags):
                run = subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        script,
                        "test",
                        "--gateway-test",
                        "dummy",
                        "--built-probe",
                        "dummy",
                        *flags,
                    ],
                    capture_output=True,
                    check=False,
                )
                self.assertEqual(run.returncode, 2)
                self.assertIn(b"error:", run.stderr)

    def test_gateway_must_be_executable_and_match_the_mounted_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "gateway with spaces"
            path.write_bytes(b"v1")
            pin = digest(path, "gateway")
            with self.assertRaises(ValueError):
                verify_daemon(path, pin)
            path.chmod(0o700)
            self.assertEqual(verify_daemon(path, pin.upper()), pin)
            path.write_bytes(b"v2")
            with self.assertRaisesRegex(ValueError, "mismatch"):
                verify_daemon(path, pin)

    def test_digest_refuses_missing_files_and_partial_pins(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "image"
            with self.assertRaisesRegex(ValueError, "Missing"):
                digest(path, "DMG")
            path.write_bytes(b"abc")
            with self.assertRaisesRegex(ValueError, "mismatch"):
                digest(path, "DMG", "ba7816bf")


class ResultTests(unittest.TestCase):
    def setUp(self):
        self.device = {
            "deviceId": "private-id",
            "deviceName": "private-name",
            "modelName": "iPhone 18 Pro",
            "osVersion": "27.2",
            "platform": "iOS Simulator",
        }
        self.case = {
            "nodeType": "Test Case",
            "nodeIdentifier": TEST + "()",
            "result": "Passed",
        }
        self.suite = {"nodeType": "Test Suite", "children": [self.case]}
        self.results = {"devices": [self.device], "testNodes": [self.suite]}

    def test_hosted_requires_authenticated_endpoint_and_revocation(self):
        hosted = (
            b"Authenticated session through hosted relay https://sfo3.relay.sheprd.org"
        )
        revoked = b"Live node closed, relay redial refused, node token and operator key rejected"
        verify_transport(True, hosted + b"\n" + revoked)
        verify_transport(False, revoked)
        for diagnostics in (hosted, revoked, b"", hosted + b".example.net\n" + revoked):
            with self.assertRaises(ValueError):
                verify_transport(True, diagnostics)

    def test_loopback_and_hosted_reports_cannot_claim_physical_delivery(self):
        self.device["deviceName"] = "Physical iPhone on cellular"
        revoked = b"Live node closed, relay redial refused, node token and operator key rejected"
        sfo = b"Authenticated session through hosted relay https://sfo3.relay.sheprd.org\n"
        for hosted, log in ((False, revoked), (True, sfo + revoked)):
            self.device["platform"] = "iOS Simulator"
            report = simulator_report(self.results, "private-id", hosted, log)
            self.assertEqual(report["device"]["platform"], "iOS Simulator")
            self.assertEqual(report["physical_cellular"], "untested")
            self.assertNotIn(self.device["deviceName"], json.dumps(report))
            self.assertEqual("loopback" in report["transport"], not hosted)
            self.device["platform"] = "iOS"
            with self.assertRaises(ValueError):
                simulator_report(self.results, "private-id", hosted, log)

    def test_restricted_requires_both_host_confirmation_and_correct_native_case(self):
        marker = b"Scoped approval, gateway restart, grant revocation and denied redial passed"
        with self.assertRaises(ValueError):
            restricted_report(self.results, "private-id", marker)
        self.case["nodeIdentifier"] = RESTRICTED_TEST + "()"
        for diagnostics in (b"", marker + b" (partial)", b"temporary key"):
            with self.assertRaises(ValueError):
                restricted_report(self.results, "private-id", diagnostics)
        report = restricted_report(
            self.results, "private-id", b"private diagnostic\n" + marker
        )
        self.assertNotIn("private diagnostic", json.dumps(report))
        self.assertEqual(report["physical_cellular"], "untested")
        self.assertIn("loopback", report["transport"])
        with self.assertRaises(ValueError):
            simulator_evidence(self.results, "private-id")
        self.device["platform"] = "iOS"
        with self.assertRaises(ValueError):
            restricted_report(self.results, "private-id", marker)

    def test_only_device_class_model_and_os_are_published(self):
        result = simulator_evidence(self.results, "private-id")
        self.assertEqual(set(result), {"modelName", "osVersion", "platform"})
        self.assertNotIn("private", json.dumps(result))

    def test_rejects_wrong_target_or_platform(self):
        with self.assertRaises(ValueError):
            simulator_evidence(self.results, "other")
        self.device["platform"] = "iOS"
        with self.assertRaises(ValueError):
            simulator_evidence(self.results, "private-id")

    def test_requires_one_passing_lifecycle_case(self):
        for cases in (
            [],
            [self.case, self.case],
            [dict(self.case, result="Skipped")],
            [dict(self.case, result="Failed")],
            [dict(self.case, nodeIdentifier="GatewayTests/other()")],
        ):
            with self.subTest(cases=cases), self.assertRaises(ValueError):
                self.suite["children"] = cases
                simulator_evidence(self.results, "private-id")


if __name__ == "__main__":
    unittest.main()
