@testable import Moltis
import XCTest

@MainActor
final class DemoModeTests: XCTestCase {
    func testStartDemoSeedsAllStoresOffline() {
        let connection = ConnectionStore()
        connection.startDemo()

        XCTAssertTrue(connection.isDemoMode)
        XCTAssertEqual(connection.state, .connected)
        XCTAssertNil(connection.server)
        XCTAssertTrue(connection.canOrganizeChats)
        XCTAssertTrue(connection.canListProjects)
        XCTAssertTrue(connection.canCreateProject)
        XCTAssertTrue(connection.canChangeModel)
        XCTAssertTrue(connection.canDeleteSession)

        XCTAssertEqual(connection.sessionStore.sessions.count, 5)
        XCTAssertEqual(connection.modelStore.models.count, 3)
        XCTAssertEqual(connection.modelStore.selectedModelId, DemoFixtures.defaultModelId)
        XCTAssertEqual(connection.assistantStore.spaces.count, 3)
        XCTAssertEqual(connection.assistantStore.cronJobs.count, 3)
        XCTAssertEqual(connection.assistantStore.channels.count, 2)
        XCTAssertEqual(connection.assistantStore.sendersAwaitingApproval.count, 1)
        XCTAssertEqual(connection.assistantStore.mcpServers.count, 2)
        XCTAssertEqual(connection.assistantStore.skills.count, 3)
        XCTAssertTrue(connection.assistantStore.soulLoaded)
        XCTAssertFalse(connection.assistantStore.soulText.isEmpty)

        XCTAssertEqual(connection.chatStore.currentSessionKey, "main")
        XCTAssertTrue(connection.chatStore.sessionReady)
        XCTAssertEqual(connection.chatStore.messages.count, 2)
    }

    func testDemoSessionSwitchRetainsTranscriptAndMarksRead() async {
        let connection = ConnectionStore()
        connection.startDemo()

        let releaseSession = connection.sessionStore.sessions.first { $0.key == "demo:ios-release" }
        XCTAssertEqual(releaseSession?.unreadCount, 2)

        await connection.chatStore.switchSession(key: "demo:ios-release")
        XCTAssertEqual(connection.chatStore.currentSessionKey, "demo:ios-release")
        XCTAssertEqual(connection.chatStore.messages.count, 2)
        let updatedRelease = connection.sessionStore.sessions.first { $0.key == "demo:ios-release" }
        XCTAssertEqual(updatedRelease?.unreadCount, 0)

        await connection.chatStore.switchSession(key: "demo:tokyo-trip")
        XCTAssertEqual(connection.modelStore.selectedModelId, "gpt-5.4")

        await connection.chatStore.switchSession(key: "main")
        XCTAssertEqual(connection.chatStore.messages.count, 2)
    }

    func testDemoSendMessageStreamsAndCompletesLocally() async {
        let connection = ConnectionStore()
        connection.startDemo()

        guard let key = await connection.sessionStore.createSession() else {
            return XCTFail("Expected demo session key")
        }
        await connection.chatStore.switchSession(key: key)
        connection.chatStore.draftMessage = "Show me some Swift code"
        await connection.chatStore.sendMessage()
        await connection.chatStore.demoReplyTask?.value

        XCTAssertFalse(connection.chatStore.isStreaming)
        XCTAssertFalse(connection.chatStore.sending)
        XCTAssertEqual(connection.chatStore.messages.count, 2)
        XCTAssertEqual(connection.chatStore.messages[0].role, .user)
        XCTAssertEqual(connection.chatStore.messages[1].role, .assistant)
        XCTAssertTrue(connection.chatStore.messages[1].text.contains("Demo Mode"))
        XCTAssertTrue(connection.chatStore.messages[1].text.contains("```swift"))

        let session = connection.sessionStore.sessions.first { $0.key == key }
        XCTAssertEqual(session?.title, "Show me some Swift code")
        XCTAssertEqual(session?.messageCount, 2)

        await connection.chatStore.compactSession()
        XCTAssertEqual(connection.chatStore.messages.count, 3)

        await connection.chatStore.clearSession()
        XCTAssertTrue(connection.chatStore.messages.isEmpty)
    }

    func testDemoSearchOrganizeAndDeleteSessions() async {
        let connection = ConnectionStore()
        connection.startDemo()

        let matches = await connection.sessionStore.querySessions(query: "Tokyo")
        XCTAssertEqual(matches?.map(\.key), ["demo:tokyo-trip"])

        await connection.sessionStore.organize("demo:tokyo-trip", pin: true)
        XCTAssertTrue(
            connection.sessionStore.sessions.first { $0.key == "demo:tokyo-trip" }?.pinned == true
        )

        await connection.sessionStore.deleteSession(key: "demo:home-server")
        XCTAssertFalse(connection.sessionStore.sessions.contains { $0.key == "demo:home-server" })
    }

    func testDemoModelSelectionUpdatesLocally() async {
        let connection = ConnectionStore()
        connection.startDemo()

        await connection.modelStore.selectModel(id: "gpt-5.4")
        XCTAssertEqual(connection.modelStore.selectedModelId, "gpt-5.4")
    }

    func testDemoAssistantMutationsStayInMemoryWithoutPersisting() async throws {
        let suiteName = "org.moltis.ios.tests.demo.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let connection = ConnectionStore()
        connection.assistantStore = AssistantStore(connectionStore: connection, defaults: defaults)
        connection.startDemo()

        let toggled = await connection.assistantStore.toggleCron(id: "cron-morning-brief", enabled: false)
        XCTAssertTrue(toggled)
        XCTAssertEqual(
            connection.assistantStore.cronJobs.first { $0.id == "cron-morning-brief" }?.enabled,
            false
        )
        XCTAssertEqual(connection.assistantStore.cronStatus?.enabledCount, 1)

        let ranCron = await connection.assistantStore.runCron(id: "cron-dep-audit")
        XCTAssertTrue(ranCron)

        let ranHeartbeat = await connection.assistantStore.runHeartbeat()
        XCTAssertTrue(ranHeartbeat)

        let sender = try XCTUnwrap(connection.assistantStore.pendingSenders.first)
        let approved = await connection.assistantStore.approveSender(sender)
        XCTAssertTrue(approved)
        XCTAssertTrue(connection.assistantStore.sendersAwaitingApproval.isEmpty)

        let updatedIdentity = await connection.assistantStore.updateIdentity(
            name: "Demo Crab",
            emoji: "🦀",
            theme: "Playground"
        )
        XCTAssertTrue(updatedIdentity)
        XCTAssertEqual(connection.agentName, "Demo Crab")
        XCTAssertEqual(connection.agentEmoji, "🦀")

        let updatedSoul = await connection.assistantStore.updateSoul("# Custom Demo Soul")
        XCTAssertTrue(updatedSoul)
        XCTAssertEqual(connection.assistantStore.soulText, "# Custom Demo Soul")

        let toggledVoice = await connection.assistantStore.setVoicewake(enabled: true)
        XCTAssertTrue(toggledVoice)
        XCTAssertTrue(connection.assistantStore.voice.voicewakeEnabled)

        // Demo mode must never write cache or space customizations to UserDefaults.
        XCTAssertNil(defaults.data(forKey: "moltis.assistant.cache.demo"))
        XCTAssertNil(defaults.data(forKey: "moltis.assistant.spaces.demo"))
    }

    func testDemoSwitchSessionMidStreamFinalizesPartialReply() async {
        let connection = ConnectionStore()
        connection.startDemo()

        connection.chatStore.draftMessage = "Tell me about routines"
        await connection.chatStore.sendMessage()
        XCTAssertTrue(connection.chatStore.isStreaming)

        await connection.chatStore.switchSession(key: "demo:ios-release")
        XCTAssertFalse(connection.chatStore.isStreaming)

        await connection.chatStore.switchSession(key: "main")
        XCTAssertFalse(connection.chatStore.isStreaming)
        XCTAssertTrue(connection.chatStore.messages.allSatisfy { !$0.isStreaming })
    }

    func testDisconnectExitsDemoModeAndResetsStores() async {
        let connection = ConnectionStore()
        connection.startDemo()

        await connection.disconnect()
        XCTAssertFalse(connection.isDemoMode)
        XCTAssertEqual(connection.state, .disconnected)
        XCTAssertTrue(connection.sessionStore.sessions.isEmpty)
        XCTAssertTrue(connection.chatStore.messages.isEmpty)
        XCTAssertTrue(connection.assistantStore.spaces.isEmpty)
    }
}
