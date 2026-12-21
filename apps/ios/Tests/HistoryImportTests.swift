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

    func testChatSelectionSendsOnlyReviewedRevisions() throws {
        var review = HistoryReview()
        review.scope = .chosen
        review.chats = [
            .init(key: "first", revision: "A", title: "Tea", messages: 1, updated: nil, existing: false),
            .init(key: "second", revision: "B", title: "Coffee", messages: 2, updated: nil, existing: true)
        ]
        review.picked = ["second"]
        XCTAssertEqual(review.options["selection"] as? [String: String], ["second": "B"])
        XCTAssertEqual(review.options["suggest"] as? Bool, false)
        review.scope = .recent
        XCTAssertNil(review.options["selection"])
        XCTAssertEqual(review.options["recent"] as? Bool, true)
    }

    func testSuggestionsRequireExplicitApprovalAndIncludeEdits() throws {
        let json = """
        {"id":"tea","key":"a","title":"Drinks","category":"About you","text":"I like tea","mentions":2,"approved":true}
        """
        var review = HistoryReview()
        review.ideas = [try JSONDecoder().decode(MemoryProposal.self, from: Data(json.utf8))]
        XCTAssertTrue(review.approvals.isEmpty)
        review.ideas[0].approved = true
        review.ideas[0].text = "I like green tea"
        XCTAssertEqual(review.approvals, [["id": "tea", "key": "a", "text": "I like green tea"]])
    }
}
