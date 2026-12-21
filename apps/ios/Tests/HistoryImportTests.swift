@testable import Moltis
import UIKit
import XCTest

@MainActor
final class HistoryImportTests: XCTestCase {
    func testHistoryImportHandlesUnavailableSource() throws {
        let data = Data("""
        {"sources":[{"source":"codex","title":"Codex","count":2},{"source":"hermes","title":"Hermes","count":null}]}
        """.utf8)
        let scan = try JSONDecoder().decode(HistoryScan.self, from: data)
        XCTAssertEqual(scan.sources.map(\.id), ["codex", "hermes"])
        XCTAssertEqual(scan.sources.first?.count, 2)
        XCTAssertNil(scan.sources.last?.count)
        XCTAssertEqual(scan.sources.last?.subtitle, "Unavailable")
    }

    func testProviderIconsUseBundledArtwork() {
        for (source, asset) in [
            "codex": "brand-codex", "claude": "brand-claude-code",
            "hermes": "brand-hermes", "openclaw": "brand-openclaw"
        ] {
            let archive = HistoryScan.Archive(source: source, title: "Custom label", count: 1)
            XCTAssertEqual(archive.icon.assetName, asset)
            XCTAssertNotNil(UIImage(named: asset), "Missing artwork for \(source)")
            XCTAssertEqual(archive.subtitle, "1 chat")
        }
    }

    func testExportsAndUnknownProvidersUseArchiveIcon() {
        for source in ["exports", "future"] {
            let archive = HistoryScan.Archive(source: source, title: "Custom label", count: 2)
            XCTAssertNil(archive.icon.assetName)
            XCTAssertEqual(archive.icon.fallbackSymbol, "archivebox.fill")
            XCTAssertEqual(archive.subtitle, "2 chats")
        }
    }

    func testImportSummaryOmitsEmptyCountsAndKeepsFailures() {
        let success = HistoryImportView.Report(imported: 3, skipped: 0, failed: 0, memories: 1, memoryErrors: 0)
        XCTAssertEqual(success.summary, "3 imported · 1 note")
        let partial = HistoryImportView.Report(imported: 0, skipped: 2, failed: 1, memories: 0, memoryErrors: 1)
        XCTAssertEqual(partial.summary, "0 imported · 2 skipped · 1 failed · 1 note error")
    }
}
