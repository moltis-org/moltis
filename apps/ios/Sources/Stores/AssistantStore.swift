import Foundation
import os

@MainActor
final class AssistantStore: ObservableObject {
    @Published var identity: AgentIdentitySummary = .defaultIdentity
    @Published var usage: UsageSummary?
    @Published var memory: MemorySummary?
    @Published var heartbeat: HeartbeatSummary?
    @Published var cronStatus: CronStatusSummary?
    @Published var cronJobs: [CronJobItem] = []
    @Published var channels: [ChannelSummary] = []
    @Published var pendingSenders: [PendingChannelSender] = []
    @Published var mcpServers: [McpServerSummary] = []
    @Published var skills: [SkillSummary] = []
    @Published var projects: [ProjectSummary] = []
    @Published var voice: VoiceSummary = .empty
    @Published var soulText = ""
    @Published var soulLoaded = false
    @Published var isLoadingSoul = false
    @Published var soulLoadError: String?
    @Published var spaces: [SpaceItem] = []
    @Published var selectedRoutineFilter: SpaceRoutineContext = .all

    @Published var isLoadingOverview = false
    @Published var isLoadingRoutines = false
    @Published var isLoadingSpaces = false
    @Published var actionInFlight: Set<String> = []
    @Published var statusMessage: String?
    @Published var errorMessage: String?
    @Published var lastRefreshed: Date?
    @Published var restrictedCapabilities = false

    weak var connectionStore: ConnectionStore?
    let defaults: UserDefaults
    let logger = Logger(subsystem: "org.moltis.ios", category: "assistant")
    var customizations: [String: SpaceCustomization] = [:]
    var activeServerKey = "default"

    init(connectionStore: ConnectionStore?, defaults: UserDefaults = .standard) {
        self.connectionStore = connectionStore
        self.defaults = defaults
    }

    // MARK: - Derived properties

    var filteredSpaces: [SpaceItem] {
        spaces.filter { $0.matches(context: selectedRoutineFilter) }
    }

    var sendersAwaitingApproval: [PendingChannelSender] {
        pendingSenders.filter { $0.hasPendingOtp || !$0.allowed }
    }

    var onlineChannelCount: Int {
        channels.filter(\.isOnline).count
    }

    var totalMcpToolCount: Int {
        mcpServers.filter(\.enabled).reduce(0) { $0 + $1.toolCount }
    }

    // MARK: - Lifecycle & caching

    func configure(serverId: UUID?) {
        if isDemoMode {
            rebuildSpaces()
            return
        }
        let nextKey = serverId?.uuidString ?? "default"
        if nextKey != activeServerKey {
            activeServerKey = nextKey
        }
        loadCachedState(for: activeServerKey)
        rebuildSpaces()
    }

    func reset() {
        identity = .defaultIdentity
        usage = nil
        memory = nil
        heartbeat = nil
        cronStatus = nil
        cronJobs = []
        channels = []
        pendingSenders = []
        mcpServers = []
        skills = []
        projects = []
        voice = .empty
        soulText = ""
        soulLoaded = false
        isLoadingSoul = false
        soulLoadError = nil
        spaces = []
        customizations = [:]
        statusMessage = nil
        errorMessage = nil
        lastRefreshed = nil
        restrictedCapabilities = false
        actionInFlight = []
    }

    // MARK: - Refresh operations

    func refreshAll() async {
        if isDemoMode {
            rebuildSpaces()
            lastRefreshed = Date()
            return
        }
        configure(serverId: connectionStore?.server?.id)
        guard connectionStore?.state.isConnected == true else { return }
        await refreshOverview()
        await refreshRoutines()
        await refreshSpaces()
        await refreshSkills()
        await refreshVoiceConfig()
        lastRefreshed = Date()
        persistCache()
    }

    func refreshOverview() async {
        if isDemoMode { return }
        guard let client = connectionStore?.graphqlClient else { return }
        isLoadingOverview = true
        defer { isLoadingOverview = false }
        do {
            let overview = try await client.fetchAssistantOverview()
            identity = overview.identity
            usage = overview.usage
            memory = overview.memory
            heartbeat = overview.heartbeat
            connectionStore?.agentName = overview.identity.name
            connectionStore?.agentEmoji = overview.identity.emoji
            restrictedCapabilities = false
            persistCache()
        } catch {
            handleQueryError(error, scope: "overview")
        }
    }

    func refreshRoutines() async {
        if isDemoMode { return }
        guard let client = connectionStore?.graphqlClient else { return }
        isLoadingRoutines = true
        defer { isLoadingRoutines = false }
        do {
            let routines = try await client.fetchRoutines()
            cronStatus = routines.cronStatus
            cronJobs = routines.cronJobs
            mcpServers = routines.mcpServers
            restrictedCapabilities = false
        } catch {
            handleQueryError(error, scope: "routines")
        }
        await refreshChannelsAndSenders()
        persistCache()
    }

    func refreshSpaces() async {
        if isDemoMode {
            rebuildSpaces()
            return
        }
        guard let client = connectionStore?.graphqlClient else {
            rebuildSpaces()
            return
        }
        isLoadingSpaces = true
        defer { isLoadingSpaces = false }
        do {
            projects = try await client.fetchProjects()
            rebuildSpaces()
            persistCache()
        } catch {
            rebuildSpaces()
            handleQueryError(error, scope: "projects")
        }
    }

    func refreshSkills() async {
        if isDemoMode { return }
        guard let client = connectionStore?.graphqlClient else { return }
        do {
            skills = try await client.fetchSkills()
            persistCache()
        } catch {
            handleQueryError(error, scope: "skills")
        }
    }

    func refreshVoiceConfig() async {
        if isDemoMode { return }
        guard let client = connectionStore?.graphqlClient else { return }
        do {
            voice = try await client.fetchVoiceConfig()
            persistCache()
        } catch {
            handleQueryError(error, scope: "voice")
        }
    }

    func rebuildSpaces() {
        let sessions = connectionStore?.sessionStore.sessions ?? []
        spaces = AssistantModelMapper.buildSpaces(
            projects: projects,
            customizations: customizations,
            sessions: sessions
        )
    }
}

// MARK: - Persistence helpers

extension AssistantStore {
    func handleQueryError(_ error: Error, scope: String) {
        let message = error.localizedDescription.lowercased()
        let isRestricted = message.contains("unauthorized")
            || message.contains("forbidden")
            || message.contains("scope")
            || message.contains("relay")
            || message.contains("no api key")
        if isRestricted {
            restrictedCapabilities = true
            logger.debug("Restricted capability for \(scope, privacy: .public): \(error.localizedDescription)")
        } else {
            logger.debug("Assistant query failed (\(scope, privacy: .public)): \(error.localizedDescription)")
        }
    }

    func loadCachedState(for serverKey: String) {
        if let data = defaults.data(forKey: "moltis.assistant.spaces.\(serverKey)"),
           let decoded = try? JSONDecoder().decode([String: SpaceCustomization].self, from: data) {
            customizations = decoded
        } else {
            customizations = [:]
        }

        guard let data = defaults.data(forKey: "moltis.assistant.cache.\(serverKey)"),
              let snapshot = try? JSONDecoder().decode(AssistantCacheSnapshot.self, from: data) else {
            return
        }
        if let overview = snapshot.overview {
            identity = overview.identity
            usage = overview.usage
            memory = overview.memory
            heartbeat = overview.heartbeat
        }
        if let routines = snapshot.routines {
            cronStatus = routines.cronStatus
            cronJobs = routines.cronJobs
            channels = routines.channels
            pendingSenders = routines.pendingSenders
            mcpServers = routines.mcpServers
        }
        skills = snapshot.skills
        projects = snapshot.projects
        voice = snapshot.voice
        soulText = snapshot.soulText
        lastRefreshed = snapshot.lastUpdated
    }

    func persistCache() {
        guard !isDemoMode else { return }
        let overview = AssistantOverviewSnapshot(
            identity: identity,
            usage: usage ?? UsageSummary(totalInputTokens: 0, totalOutputTokens: 0, sessionCount: 0, costUsd: nil),
            memory: memory ?? MemorySummary(enabled: false, fileCount: 0, chunkCount: 0, backend: nil),
            heartbeat: heartbeat ?? HeartbeatSummary(
                enabled: false, every: nil, model: nil, prompt: nil,
                deliver: false, channel: nil, promptSource: nil, hasPrompt: false
            )
        )
        let routines = RoutinesSnapshot(
            cronStatus: cronStatus ?? CronStatusSummary(running: false, jobCount: 0, enabledCount: 0, nextRunAt: nil),
            cronJobs: cronJobs,
            channels: channels,
            pendingSenders: pendingSenders,
            mcpServers: mcpServers
        )
        let snapshot = AssistantCacheSnapshot(
            overview: overview,
            routines: routines,
            skills: skills,
            projects: projects,
            voice: voice,
            soulText: soulText,
            lastUpdated: lastRefreshed
        )
        if let data = try? JSONEncoder().encode(snapshot) {
            defaults.set(data, forKey: "moltis.assistant.cache.\(activeServerKey)")
        }
    }

    func persistCustomizations() {
        guard !isDemoMode else { return }
        if let data = try? JSONEncoder().encode(customizations) {
            defaults.set(data, forKey: "moltis.assistant.spaces.\(activeServerKey)")
        }
    }
}

extension AssistantStore {
    func refreshChannelsAndSenders() async {
        if isDemoMode { return }
        guard let connectionStore, connectionStore.state.isConnected else { return }
        do {
            let statusResp = try await connectionStore.wsClient.send(method: "channels.status")
            guard statusResp.ok == true, let payload = statusResp.payload?.value as? [String: Any] else {
                return
            }
            let loadedChannels = AssistantModelMapper.mapChannelsRPC(payload)
            channels = loadedChannels

            var aggregatedSenders: [PendingChannelSender] = []
            for channel in loadedChannels {
                guard let accountId = channel.accountId, !accountId.isEmpty else { continue }
                var params: [String: AnyCodable] = ["account_id": AnyCodable(accountId)]
                if !channel.type.isEmpty {
                    params["type"] = AnyCodable(channel.type)
                }
                if let sendersResp = try? await connectionStore.wsClient.send(
                    method: "channels.senders.list",
                    params: params
                ),
                   sendersResp.ok == true,
                   let sendersPayload = sendersResp.payload?.value as? [String: Any] {
                    aggregatedSenders.append(
                        contentsOf: AssistantModelMapper.mapSendersRPC(sendersPayload, channel: channel)
                    )
                }
            }
            pendingSenders = aggregatedSenders
        } catch {
            handleQueryError(error, scope: "channels")
        }
    }

    func refreshSoul() async {
        if isDemoMode {
            soulLoaded = true
            soulLoadError = nil
            return
        }
        guard let connectionStore, connectionStore.state.isConnected else {
            soulLoadError = "Connect to your gateway to load SOUL.md."
            return
        }
        isLoadingSoul = true
        soulLoadError = nil
        defer { isLoadingSoul = false }
        do {
            let response = try await connectionStore.wsClient.send(method: "agent.identity.get")
            guard response.ok == true, let dict = response.payload?.value as? [String: Any] else {
                soulLoadError = response.error?.message ?? "Could not load SOUL.md from gateway."
                return
            }
            soulText = dict["soul"] as? String ?? ""
            if let name = dict["name"] as? String, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                identity.name = name
                connectionStore.agentName = name
            }
            if let emoji = dict["emoji"] as? String, !emoji.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                identity.emoji = emoji
                connectionStore.agentEmoji = emoji
            }
            if let theme = dict["theme"] as? String, !theme.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                identity.theme = theme
            }
            soulLoaded = true
            persistCache()
        } catch {
            soulLoadError = "Could not load SOUL.md: \(error.localizedDescription)"
            logger.debug("Could not fetch SOUL.md: \(error.localizedDescription)")
        }
    }
}
