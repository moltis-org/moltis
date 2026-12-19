@testable import Moltis
import SwiftUI
import XCTest

@MainActor
final class SettingsDesignTests: XCTestCase {
    func testCategoryOrderAndSymbols() {
        let categories = GatewaySettingsCategory.allCases
        XCTAssertEqual(categories, [.assistant, .channels, .tools, .automation, .security, .system])
        XCTAssertEqual(Set(categories.map(\.title)).count, categories.count)
        for category in categories {
            XCTAssertNotNil(UIImage(systemName: category.symbol), category.title)
        }
    }

    func testRowStacksLongValuesAtCompactWidths() {
        let row = SettingsRowLabel(
            title: "Model Providers", detail: "Anthropic, OpenAI, Google Gemini",
            symbol: "key.fill", color: .blue, subtitle: "API keys and connections"
        )
        let wide = measure(row, width: 680)
        let compact = measure(row, width: 280)
        XCTAssertGreaterThan(compact.height, wide.height)
        XCTAssertLessThanOrEqual(compact.width, 280)
        let large = measure(row.dynamicTypeSize(.accessibility3), width: 280)
        XCTAssertGreaterThan(large.height, compact.height)
        XCTAssertLessThanOrEqual(large.width, 280)
    }

    func testPinGrowsWithDynamicType() {
        let pin = SettingsPinLabel(
            title: "Default Model", value: "Claude Sonnet 4.6", symbol: "sparkles", tint: .purple
        )
        let normal = measure(pin, width: 154)
        let large = measure(pin.dynamicTypeSize(.accessibility3), width: 154)
        XCTAssertGreaterThanOrEqual(normal.height, MoltisTokens.Size.tapTarget)
        XCTAssertGreaterThan(large.height, normal.height)
        XCTAssertLessThanOrEqual(large.width, 154)
    }

    private func measure(_ view: some View, width: CGFloat) -> CGSize {
        let host = UIHostingController(rootView: view)
        return host.sizeThatFits(in: CGSize(width: width, height: 2_000))
    }
}
