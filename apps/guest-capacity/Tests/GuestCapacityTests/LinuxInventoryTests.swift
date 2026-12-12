import Foundation
@testable import GuestCapacity
import XCTest

final class LinuxInventoryTests: XCTestCase {
    func testLoginPromptAndMixedConsoleLineEndings() {
        let greeting = "\r\r\nUbuntu 24.04.5 LTS ubuntu hvc0\r\n\r\nubuntu login: "
        for separator in ["", "\r\n"] {
            let transcript = greeting + separator + "MOLTIS_BEGIN aarch64\r\n"
                + "MOLTIS_UPTIME 156.29\nMOLTIS_TOOL curl /usr/bin/curl\r\n"
                + "MOLTIS_MISSING chromium\r\nMOLTIS_END\r\nMOLTIS_TOOL stale /tmp/stale\n"
            XCTAssertEqual(LinuxInventory.records(in: Data(transcript.utf8)), [
                "MOLTIS_BEGIN aarch64", "MOLTIS_UPTIME 156.29", "MOLTIS_TOOL curl /usr/bin/curl",
                "MOLTIS_MISSING chromium", "MOLTIS_END"
            ])
        }
    }

    func testIncompleteOrInvalidInventoryFailsClosed() {
        for transcript in [
            "MOLTIS_BEGIN aarch64\nMOLTIS_TOOL git /usr/bin/git\n",
            "MOLTIS_BEGIN x86_64\nMOLTIS_MISSING git\nMOLTIS_END",
            "MOLTIS_BEGIN aarch64\nMOLTIS_END",
            "MOLTIS_BEGIN aarch64\nMOLTIS_MISSING git\nMOLTIS_BEGIN aarch64\nMOLTIS_END",
            "MOLTIS_BEGIN aarch64\nMOLTIS_TOOL curl \u{1b}[0m\nMOLTIS_END"
        ] {
            XCTAssertNil(LinuxInventory.records(in: Data(transcript.utf8)))
        }
    }
}
