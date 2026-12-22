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

    func testGatewayDestinationsHaveValidSymbolsAndCategories() {
        for destination in GatewaySettingDestination.allCases {
            XCTAssertNotNil(UIImage(systemName: destination.symbol), destination.title)
            XCTAssertFalse(destination.title.isEmpty)
            XCTAssertFalse(destination.webSectionId.isEmpty)
            XCTAssertFalse(destination.description.isEmpty)
        }
    }

    func testSettingsSearchIndexMatchesTitlesAliasesAndPreservesSectionOrder() {
        XCTAssertTrue(SettingsSearchIndex.search("").isEmpty)
        XCTAssertTrue(SettingsSearchIndex.search("   ").isEmpty)
        XCTAssertTrue(SettingsSearchIndex.search("zzz-nonexistent-setting").isEmpty)

        let faceIdGroups = SettingsSearchIndex.search("Face ID")
        XCTAssertEqual(faceIdGroups.map(\.section), [.thisIPhone])
        XCTAssertEqual(faceIdGroups.first?.items.first?.route, .appPreferences)

        let anthropicGroups = SettingsSearchIndex.search("anthropic")
        XCTAssertEqual(anthropicGroups.map(\.section), [.gateway(.assistant)])
        XCTAssertEqual(anthropicGroups.first?.items.first?.route, .modelProviders)

        let dockerGroups = SettingsSearchIndex.search("docker")
        XCTAssertEqual(dockerGroups.map(\.section), [.gateway(.tools)])
        XCTAssertEqual(dockerGroups.first?.items.first?.route, .managedSection(.sandboxes))

        // Multi-token search narrows accurately.
        let cronGroups = SettingsSearchIndex.search("scheduled cron")
        XCTAssertEqual(cronGroups.map(\.section), [.gateway(.automation)])
        XCTAssertEqual(cronGroups.first?.items.first?.id, "scheduled-jobs")

        let membershipGroups = SettingsSearchIndex.search("chatgpt")
        XCTAssertEqual(membershipGroups.first?.items.first?.route, .modelProviders)

        let agentGroups = SettingsSearchIndex.search("acp")
        XCTAssertEqual(agentGroups.map(\.section), [.gateway(.assistant)])
        XCTAssertEqual(agentGroups.first?.items.first?.route, .codingAgents)

        let modelGroups = SettingsSearchIndex.search("default model")
        XCTAssertEqual(modelGroups.first?.items.first?.id, "chat-model")
        XCTAssertEqual(modelGroups.first?.items.first?.title, "Chat Model")
    }

    func testTransportDescriptionDistinguishesHttpHttpsRelayAndDemo() {
        XCTAssertEqual(
            GatewaySettingsSummary.transportDescription(
                isDemoMode: true, isConnected: true, isRelay: false, urlScheme: nil
            ),
            "Demo Mode (Local)"
        )
        XCTAssertEqual(
            GatewaySettingsSummary.transportDescription(
                isDemoMode: false, isConnected: false, isRelay: false, urlScheme: "https"
            ),
            "Disconnected"
        )
        XCTAssertEqual(
            GatewaySettingsSummary.transportDescription(
                isDemoMode: false, isConnected: true, isRelay: true, urlScheme: "https"
            ),
            "Sheprd Relay (E2E)"
        )
        XCTAssertEqual(
            GatewaySettingsSummary.transportDescription(
                isDemoMode: false, isConnected: true, isRelay: false, urlScheme: "https"
            ),
            "Direct HTTPS"
        )
        XCTAssertEqual(
            GatewaySettingsSummary.transportDescription(
                isDemoMode: false, isConnected: true, isRelay: false, urlScheme: "http"
            ),
            "Direct HTTP"
        )
    }

    func testGatewaySettingsSummaryInDemoModeAndOfflineState() {
        let connection = ConnectionStore()
        let offlineSummary = GatewaySettingsSummary(
            connectionStore: connection,
            assistantStore: connection.assistantStore,
            modelStore: connection.modelStore
        )
        for category in GatewaySettingsCategory.allCases {
            XCTAssertEqual(offlineSummary.summary(for: category), "Offline")
        }
        XCTAssertFalse(offlineSummary.needsProviderSetup)

        connection.startDemo()
        let demoSummary = GatewaySettingsSummary(
            connectionStore: connection,
            assistantStore: connection.assistantStore,
            modelStore: connection.modelStore
        )
        XCTAssertEqual(demoSummary.shortModelName, "Sonnet 4.6")
        XCTAssertEqual(demoSummary.summary(for: .assistant), "Sonnet 4.6")
        XCTAssertEqual(demoSummary.summary(for: .channels), "2 online")
        XCTAssertEqual(demoSummary.summary(for: .tools), "22 tools")
        XCTAssertEqual(demoSummary.summary(for: .automation), "3 jobs")
        XCTAssertEqual(demoSummary.summary(for: .security), "1 pending")
        XCTAssertEqual(demoSummary.summary(for: .system), "Demo")
        XCTAssertFalse(demoSummary.needsProviderSetup)
    }

    private func measure(_ view: some View, width: CGFloat) -> CGSize {
        let host = UIHostingController(rootView: view)
        return host.sizeThatFits(in: CGSize(width: width, height: 2_000))
    }
}
