@testable import Moltis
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
    }
}
