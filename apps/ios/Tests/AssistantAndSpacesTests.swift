@_spi(Internal) import ApolloAPI
@testable import Moltis
import XCTest

@MainActor
final class AssistantAndSpacesTests: XCTestCase {
    func testSpaceRoutineFiltering() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let store = AssistantStore(connectionStore: nil, defaults: defaults)
        store.configure(serverId: UUID())
        store.projects = [
            makeProject(id: "morning-brief", label: "Morning Brief"),
            makeProject(id: "moltis-ios", label: "Moltis App", directory: "/repo/moltis", autoWorktree: true),
            makeProject(id: "tokyo-trip", label: "Tokyo Trip")
        ]
        store.rebuildSpaces()
        store.updateSpaceCustomization(
            spaceId: "morning-brief", emoji: "☀️", subtitle: "Daily",
            routineContexts: [.morning, .work], boundCronId: nil
        )
        store.updateSpaceCustomization(
            spaceId: "moltis-ios", emoji: "⚡️", subtitle: "iOS",
            routineContexts: [.work], boundCronId: nil
        )
        store.updateSpaceCustomization(
            spaceId: "tokyo-trip", emoji: "✈️", subtitle: "Trip",
            routineContexts: [.travel, .weekend], boundCronId: nil
        )

        store.selectedRoutineFilter = .all
        XCTAssertEqual(store.filteredSpaces.count, 3)
        store.selectedRoutineFilter = .morning
        XCTAssertEqual(store.filteredSpaces.map(\.id), ["morning-brief"])
        store.selectedRoutineFilter = .work
        XCTAssertEqual(Set(store.filteredSpaces.map(\.id)), Set(["morning-brief", "moltis-ios"]))
        store.selectedRoutineFilter = .travel
        XCTAssertEqual(store.filteredSpaces.map(\.id), ["tokyo-trip"])
        store.selectedRoutineFilter = .weekend
        XCTAssertEqual(store.filteredSpaces.map(\.id), ["tokyo-trip"])
    }

    func testChecklistAndMetricsPersistAcrossStoreReloads() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let serverId = UUID()
        let firstStore = AssistantStore(connectionStore: nil, defaults: defaults)
        firstStore.configure(serverId: serverId)
        firstStore.projects = [makeProject(id: "home-ops", label: "Home Ops")]
        firstStore.rebuildSpaces()

        firstStore.addChecklistItem(spaceId: "home-ops", title: "Order coffee beans")
        firstStore.addChecklistItem(spaceId: "home-ops", title: "Water plants")

        let firstItem = try XCTUnwrap(firstStore.spaces.first?.checklist.first)
        firstStore.toggleChecklistItem(spaceId: "home-ops", itemId: firstItem.id)
        firstStore.upsertSpaceMetric(
            spaceId: "home-ops",
            metric: SpaceMetric(label: "Budget", value: "$320", symbol: "dollarsign.circle")
        )
        XCTAssertEqual(firstStore.spaces.first?.completedChecklistCount, 1)

        let reloaded = AssistantStore(connectionStore: nil, defaults: defaults)
        reloaded.configure(serverId: serverId)
        reloaded.projects = firstStore.projects
        reloaded.rebuildSpaces()

        let reloadedSpace = try XCTUnwrap(reloaded.spaces.first)
        XCTAssertEqual(reloadedSpace.checklist.count, 2)
        XCTAssertEqual(reloadedSpace.completedChecklistCount, 1)
        XCTAssertTrue(reloadedSpace.checklist.first(where: { $0.id == firstItem.id })?.isCompleted == true)
        XCTAssertTrue(reloadedSpace.metrics.contains(where: { $0.label == "Budget" && $0.value == "$320" }))

        reloaded.removeChecklistItem(spaceId: "home-ops", itemId: firstItem.id)
        XCTAssertEqual(reloaded.spaces.first?.checklist.count, 1)
    }

    func testCreateSpaceByChattingPersistsLocalSpace() async throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let store = AssistantStore(connectionStore: nil, defaults: defaults)
        store.configure(serverId: UUID())

        let result = await store.createSpaceByChatting(
            title: "Morning Brief",
            emoji: "☀️",
            goal: "Daily schedule and urgent inbox triage",
            routineContexts: [.morning],
            starterChecklist: ["Check calendar", "Review Slack"]
        )

        XCTAssertEqual(result.space.id, "morning-brief")
        XCTAssertEqual(result.space.emoji, "☀️")
        XCTAssertEqual(result.space.checklist.count, 2)
        XCTAssertEqual(result.space.routineContexts, [.morning])
        XCTAssertTrue(store.spaces.contains(where: { $0.id == "morning-brief" }))
    }

    func testGraphQLOverviewMapping() async throws {
        let json = try parseJSON(Self.sampleOverviewJSONString)
        let data = try await MoltisAPI.FetchAssistantOverviewQuery.Data(data: json)
        let mapped = AssistantModelMapper.mapOverview(data)

        XCTAssertEqual(mapped.identity.name, "Nova")
        XCTAssertEqual(mapped.identity.emoji, "🦊")
        XCTAssertEqual(mapped.identity.theme, "coral")
        XCTAssertEqual(mapped.usage.totalTokens, 17_000)
        XCTAssertEqual(mapped.usage.formattedTotalTokens, "17.0K")
        XCTAssertEqual(mapped.usage.formattedCost, "$1.42")
        XCTAssertEqual(mapped.memory.fileCount, 14)
        XCTAssertEqual(mapped.memory.chunkCount, 328)
        XCTAssertEqual(mapped.memory.backend, "qmd")
        XCTAssertTrue(mapped.heartbeat.enabled)
        XCTAssertEqual(mapped.heartbeat.scheduleSummary, "Every 30m")
        XCTAssertEqual(mapped.heartbeat.channel, "telegram")
    }

    func testCreateSpaceByChattingDoesNotOverwriteCollidingTitles() async throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let store = AssistantStore(connectionStore: nil, defaults: defaults)
        store.configure(serverId: UUID())

        let first = await store.createSpaceByChatting(
            title: "Trip Planner",
            emoji: "✈️",
            goal: "Japan trip",
            routineContexts: [.travel],
            starterChecklist: ["Book flights"]
        )
        let second = await store.createSpaceByChatting(
            title: "Trip-Planner",
            emoji: "🧳",
            goal: "Europe trip",
            routineContexts: [.travel],
            starterChecklist: ["Reserve train", "Pack adapter"]
        )

        XCTAssertNotEqual(first.space.id, second.space.id)
        XCTAssertEqual(store.spaces.count, 2)
        XCTAssertEqual(store.spaces.first(where: { $0.id == first.space.id })?.checklist.count, 1)
        XCTAssertEqual(store.spaces.first(where: { $0.id == second.space.id })?.checklist.count, 2)
    }

    func testJSONCustomScalarEncodesRealJSONObjectNotString() throws {
        let scalar = MoltisAPI.JSON.object([
            "id": .string("job-1"),
            "patch": .object(["enabled": .bool(true)])
        ])
        let encoded = scalar._jsonValue
        XCTAssertFalse(encoded is String)
        let data = try JSONSerialization.data(withJSONObject: encoded)
        let parsed = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertEqual(parsed["id"] as? String, "job-1")
        let patch = try XCTUnwrap(parsed["patch"] as? [String: Any])
        XCTAssertEqual(patch["enabled"] as? Bool, true)
    }

    func testGraphQLRoutinesAndRPCChannelMapping() async throws {
        let json = try parseJSON(Self.sampleRoutinesJSONString)
        let data = try await MoltisAPI.FetchRoutinesQuery.Data(data: json)
        let mapped = AssistantModelMapper.mapRoutines(data)

        XCTAssertTrue(mapped.cronStatus.running)
        XCTAssertEqual(mapped.cronJobs.count, 1)
        XCTAssertEqual(mapped.cronJobs.first?.name, "Morning Digest")
        XCTAssertEqual(mapped.mcpServers.first?.toolCount, 12)
        XCTAssertEqual(mapped.mcpServers.first?.isRunning, true)

        let channelsPayload: [String: Any] = [
            "channels": [[
                "name": "Personal Bot",
                "type": "telegram",
                "status": "connected",
                "account_id": "tg-main"
            ]]
        ]
        let channels = AssistantModelMapper.mapChannelsRPC(channelsPayload)
        XCTAssertEqual(channels.count, 1)
        XCTAssertEqual(channels.first?.isOnline, true)
        XCTAssertEqual(channels.first?.accountId, "tg-main")

        let channel = try XCTUnwrap(channels.first)
        let sendersPayload: [String: Any] = [
            "senders": [[
                "peer_id": "123456",
                "sender_name": "Alice",
                "username": "alice_dev",
                "message_count": 3,
                "last_seen": 1_700_000_000,
                "allowed": false,
                "otp_pending": ["code": "482910", "expires_at": 1_700_000_900]
            ]]
        ]
        let senders = AssistantModelMapper.mapSendersRPC(sendersPayload, channel: channel)
        XCTAssertEqual(senders.first?.otpCode, "482910")
        XCTAssertEqual(senders.first?.hasPendingOtp, true)
        XCTAssertEqual(senders.first?.accountId, "tg-main")
    }

    func testGraphQLVoiceMapping() async throws {
        let json = try parseJSON(Self.sampleVoiceJSONString)
        let data = try await MoltisAPI.FetchVoiceConfigQuery.Data(data: json)
        let mapped = AssistantModelMapper.mapVoice(data)

        XCTAssertTrue(mapped.ttsEnabled)
        XCTAssertEqual(mapped.ttsProvider, "elevenlabs")
        XCTAssertTrue(mapped.sttEnabled)
        XCTAssertEqual(mapped.sttProvider, "whisper")
        XCTAssertTrue(mapped.voicewakeEnabled)
    }

    func testStripMarkdownForSpeech() {
        let markdown = "## Summary\nHere is **your** [brief](https://example.com):\n```swift\nlet val = 1\n```"
        let spoken = VoiceSessionController.stripMarkdownForSpeech(markdown)
        XCTAssertFalse(spoken.contains("```"))
        XCTAssertFalse(spoken.contains("**"))
        XCTAssertTrue(spoken.contains("Summary"))
        XCTAssertTrue(spoken.contains("brief"))
        XCTAssertTrue(spoken.contains("Code block omitted."))
    }

    private func makeProject(
        id: String,
        label: String,
        directory: String? = nil,
        autoWorktree: Bool = false
    ) -> ProjectSummary {
        ProjectSummary(
            id: id,
            label: label,
            directory: directory,
            systemPrompt: nil,
            autoWorktree: autoWorktree,
            detected: directory != nil
        )
    }

    private func parseJSON(_ raw: String) throws -> JSONObject {
        let object = try JSONSerialization.jsonObject(with: Data(raw.utf8))
        return try XCTUnwrap(object as? JSONObject)
    }
}

private extension AssistantAndSpacesTests {
    static let sampleOverviewJSONString = """
    {
      "agents": {
        "__typename": "AgentQuery",
        "identity": { "__typename": "AgentIdentity", "name": "Nova", "emoji": "🦊", "theme": "coral" }
      },
      "usage": {
        "__typename": "UsageQuery",
        "status": {
          "__typename": "UsageStatus",
          "totalInputTokens": 12500,
          "totalOutputTokens": 4500,
          "sessionCount": 9
        },
        "cost": { "__typename": "UsageCost", "cost": 1.42 }
      },
      "memory": {
        "__typename": "MemoryQuery",
        "status": {
          "__typename": "MemoryStatus",
          "enabled": true,
          "fileCount": 14,
          "chunkCount": 328,
          "backend": "qmd"
        }
      },
      "heartbeat": {
        "__typename": "HeartbeatQuery",
        "status": {
          "__typename": "HeartbeatStatus",
          "config": {
            "__typename": "HeartbeatConfig",
            "enabled": true,
            "every": "30m",
            "model": "claude-sonnet",
            "prompt": "Check urgent messages",
            "deliver": true,
            "channel": "telegram"
          },
          "promptSource": "config",
          "hasPrompt": true
        }
      }
    }
    """

    static let sampleRoutinesJSONString = """
    {
      "cron": {
        "__typename": "CronQuery",
        "list": [{
          "__typename": "CronJob",
          "id": "job-morning",
          "name": "Morning Digest",
          "enabled": true,
          "deleteAfterRun": false,
          "sessionTarget": "main",
          "createdAtMs": 1700000000000,
          "updatedAtMs": 1700000060000
        }],
        "status": {
          "__typename": "CronStatus",
          "running": true,
          "jobCount": 1,
          "enabledCount": 1,
          "nextRunAtMs": 1700000120000
        }
      },
      "mcp": {
        "__typename": "McpQuery",
        "list": [{
          "__typename": "McpServer",
          "name": "github",
          "displayName": "GitHub",
          "enabled": true,
          "status": "running",
          "transport": "stdio",
          "toolCount": 12
        }]
      }
    }
    """

    static let sampleVoiceJSONString = """
    {
      "voice": {
        "__typename": "VoiceQuery",
        "config": {
          "__typename": "VoiceConfig",
          "tts": { "__typename": "VoiceTtsConfig", "enabled": true, "provider": "elevenlabs" },
          "stt": { "__typename": "VoiceSttConfig", "enabled": true, "provider": "whisper" }
        }
      },
      "voicewake": {
        "__typename": "VoicewakeQuery",
        "get": { "__typename": "VoicewakeConfig", "enabled": true }
      }
    }
    """
}
