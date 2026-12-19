#!/usr/bin/env python3
"""Verify App Store / TestFlight packaging requirements for Moltis iOS:
- PrivacyInfo.xcprivacy is present and bundled in both the app and widget targets.
- Info.plist declares export compliance and Face ID purpose strings.
- The 1024x1024 App Store icon is opaque RGB with no alpha channel.

Run after generating Moltis.xcodeproj. Uses only Python's standard library.
"""

from pathlib import Path
import plistlib
import re
import struct
import unittest

IOS = Path(__file__).resolve().parents[1]
MANIFESTS = (
    ("Moltis", IOS / "PrivacyInfo.xcprivacy"),
    ("MoltisWidgetExtension", IOS / "Widget" / "PrivacyInfo.xcprivacy"),
)


def load_manifest(path: Path) -> dict:
    return plistlib.loads(path.read_bytes())


def reasons(path: Path, category: str) -> set:
    for api in load_manifest(path)["NSPrivacyAccessedAPITypes"]:
        if api["NSPrivacyAccessedAPIType"] == category:
            return set(api["NSPrivacyAccessedAPITypeReasons"])
    return set()


class PackagingComplianceTests(unittest.TestCase):
    def test_every_target_bundles_its_privacy_manifest(self):
        project = (IOS / "Moltis.xcodeproj" / "project.pbxproj").read_text()
        bundled = len(re.findall(r"PrivacyInfo\.xcprivacy in Resources \*/,", project))
        self.assertEqual(bundled, len(MANIFESTS))
        for name, path in MANIFESTS:
            data = load_manifest(path)
            self.assertFalse(data["NSPrivacyTracking"], name)
            self.assertEqual(data["NSPrivacyTrackingDomains"], [], name)

    def test_app_declares_user_defaults_reason(self):
        self.assertEqual(
            reasons(IOS / "PrivacyInfo.xcprivacy", "NSPrivacyAccessedAPICategoryUserDefaults"),
            {"CA92.1"},
        )

    def test_info_plist_declares_export_compliance_and_face_id(self):
        info = plistlib.loads((IOS / "Info.plist").read_bytes())
        self.assertIs(info.get("ITSAppUsesNonExemptEncryption"), False)
        self.assertTrue(info.get("NSFaceIDUsageDescription"))
        self.assertTrue(info.get("CFBundleDisplayName"))
        widget_info = plistlib.loads((IOS / "Widget" / "Info.plist").read_bytes())
        self.assertTrue(widget_info.get("CFBundleDisplayName"))

    def test_app_icon_is_1024_opaque_rgb_png(self):
        icon = (IOS / "Assets.xcassets" / "AppIcon.appiconset" / "icon-1024.png").read_bytes()
        self.assertEqual(icon[:8], b"\x89PNG\r\n\x1a\n")
        # IHDR chunk starts at byte 8: length(4), "IHDR"(4), width(4), height(4), bit_depth(1), color_type(1)
        self.assertEqual(icon[12:16], b"IHDR")
        width, height, _bit_depth, color_type = struct.unpack(">IIBB", icon[16:26])
        self.assertEqual((width, height), (1024, 1024))
        # PNG color_type 2 = Truecolor RGB (no alpha channel); 4 and 6 contain alpha.
        self.assertEqual(color_type, 2, f"expected opaque RGB PNG (color_type=2), got {color_type}")


if __name__ == "__main__":
    unittest.main()
