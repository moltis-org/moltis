import Foundation

// MARK: - Composite snapshots

struct AssistantOverviewSnapshot: Codable, Equatable {
    var identity: AgentIdentitySummary
    var usage: UsageSummary
    var memory: MemorySummary
    var heartbeat: HeartbeatSummary
}

struct RoutinesSnapshot: Codable, Equatable {
    var cronStatus: CronStatusSummary
    var cronJobs: [CronJobItem]
    var channels: [ChannelSummary]
    var pendingSenders: [PendingChannelSender]
    var mcpServers: [McpServerSummary]
}

struct AssistantCacheSnapshot: Codable, Equatable {
    var overview: AssistantOverviewSnapshot?
    var routines: RoutinesSnapshot?
    var skills: [SkillSummary]
    var projects: [ProjectSummary]
    var voice: VoiceSummary
    var soulText: String
    var lastUpdated: Date?
}

// MARK: - GraphQL & Space mappers

enum AssistantModelMapper {
    static func date(fromEpochMs epochMs: Int?) -> Date? {
        guard let epochMs, epochMs > 0 else { return nil }
        return Date(timeIntervalSince1970: Double(epochMs) / 1000.0)
    }

    static func date(fromEpochSeconds epochSec: Int?) -> Date? {
        guard let epochSec, epochSec > 0 else { return nil }
        if epochSec > 10_000_000_000 {
            return Date(timeIntervalSince1970: Double(epochSec) / 1000.0)
        }
        return Date(timeIntervalSince1970: Double(epochSec))
    }

    static func mapOverview(_ data: MoltisAPI.FetchAssistantOverviewQuery.Data) -> AssistantOverviewSnapshot {
        let rawIdentity = data.agents.identity
        let identity = AgentIdentitySummary(
            name: nonEmpty(rawIdentity.name) ?? AgentIdentitySummary.defaultIdentity.name,
            emoji: nonEmpty(rawIdentity.emoji) ?? AgentIdentitySummary.defaultIdentity.emoji,
            theme: nonEmpty(rawIdentity.theme)
        )
        let rawUsage = data.usage.status
        let usage = UsageSummary(
            totalInputTokens: rawUsage.totalInputTokens ?? 0,
            totalOutputTokens: rawUsage.totalOutputTokens ?? 0,
            sessionCount: rawUsage.sessionCount ?? 0,
            costUsd: data.usage.cost.cost
        )
        let rawMemory = data.memory.status
        let memory = MemorySummary(
            enabled: rawMemory.enabled ?? false,
            fileCount: rawMemory.fileCount ?? 0,
            chunkCount: rawMemory.chunkCount ?? 0,
            backend: nonEmpty(rawMemory.backend)
        )
        let rawHeartbeat = data.heartbeat.status
        let hbConfig = rawHeartbeat.config
        let heartbeat = HeartbeatSummary(
            enabled: hbConfig?.enabled ?? false,
            every: nonEmpty(hbConfig?.every),
            model: nonEmpty(hbConfig?.model),
            prompt: nonEmpty(hbConfig?.prompt),
            deliver: hbConfig?.deliver ?? false,
            channel: nonEmpty(hbConfig?.channel),
            promptSource: nonEmpty(rawHeartbeat.promptSource),
            hasPrompt: rawHeartbeat.hasPrompt ?? false
        )
        return AssistantOverviewSnapshot(
            identity: identity,
            usage: usage,
            memory: memory,
            heartbeat: heartbeat
        )
    }

    static func mapRoutines(_ data: MoltisAPI.FetchRoutinesQuery.Data) -> RoutinesSnapshot {
        let cronStatus = mapCronStatus(data.cron)
        let cronJobs = mapCronJobs(data.cron.list)
        let mcpServers = mapMcpServers(data.mcp.list)
        return RoutinesSnapshot(
            cronStatus: cronStatus,
            cronJobs: cronJobs,
            channels: [],
            pendingSenders: [],
            mcpServers: mcpServers
        )
    }

    static func mapChannelsRPC(_ payload: [String: Any]) -> [ChannelSummary] {
        let rawList = payload["channels"] as? [[String: Any]] ?? []
        return rawList.enumerated().map { idx, item in
            let type = nonEmpty(item["type"] as? String) ?? "channel"
            let name = nonEmpty(item["name"] as? String) ?? type.capitalized
            let accountId = nonEmpty(item["account_id"] as? String) ?? nonEmpty(item["accountId"] as? String)
            let status = nonEmpty(item["status"] as? String) ?? "unknown"
            return ChannelSummary(
                id: accountId ?? "\(type)-\(name)-\(idx)",
                name: name,
                type: type,
                status: status,
                accountId: accountId
            )
        }
    }

    static func mapSendersRPC(_ payload: [String: Any], channel: ChannelSummary) -> [PendingChannelSender] {
        let rawList = payload["senders"] as? [[String: Any]] ?? []
        return rawList.compactMap { item in
            let peerId = nonEmpty(item["peer_id"] as? String)
                ?? nonEmpty(item["peerId"] as? String)
                ?? nonEmpty(item["username"] as? String)
                ?? ""
            guard !peerId.isEmpty else { return nil }
            let otp = item["otp_pending"] as? [String: Any] ?? item["otpPending"] as? [String: Any]
            let accountId = channel.accountId ?? channel.id
            return PendingChannelSender(
                id: "\(accountId):\(peerId)",
                peerId: peerId,
                senderName: nonEmpty(item["sender_name"] as? String) ?? nonEmpty(item["senderName"] as? String),
                username: nonEmpty(item["username"] as? String),
                messageCount: (item["message_count"] as? Int) ?? (item["messageCount"] as? Int) ?? 0,
                lastSeen: date(fromEpochSeconds: (item["last_seen"] as? Int) ?? (item["lastSeen"] as? Int)),
                allowed: item["allowed"] as? Bool ?? false,
                otpCode: nonEmpty(otp?["code"] as? String),
                otpExpiresAt: date(fromEpochSeconds: (otp?["expires_at"] as? Int) ?? (otp?["expiresAt"] as? Int)),
                accountId: channel.accountId,
                channelType: channel.type
            )
        }
    }

    static func mapSkills(_ data: MoltisAPI.FetchSkillsQuery.Data) -> [SkillSummary] {
        data.skills.list.compactMap { skill in
            guard let name = nonEmpty(skill.name) else { return nil }
            return SkillSummary(
                id: name,
                name: name,
                description: nonEmpty(skill.description) ?? "Installed Moltis skill",
                eligible: skill.eligible ?? true,
                isProtected: skill.protected ?? false
            )
        }
    }

    static func mapProjects(_ data: MoltisAPI.FetchProjectsQuery.Data) -> [ProjectSummary] {
        data.projects.list.compactMap { project in
            guard let id = nonEmpty(project.id) else { return nil }
            return ProjectSummary(
                id: id,
                label: nonEmpty(project.label) ?? id,
                directory: nonEmpty(project.directory),
                systemPrompt: nonEmpty(project.systemPrompt),
                autoWorktree: project.autoWorktree ?? false,
                detected: project.detected ?? false
            )
        }
    }

    static func mapVoice(_ data: MoltisAPI.FetchVoiceConfigQuery.Data) -> VoiceSummary {
        VoiceSummary(
            ttsEnabled: data.voice.config.tts?.enabled ?? false,
            ttsProvider: nonEmpty(data.voice.config.tts?.provider),
            sttEnabled: data.voice.config.stt?.enabled ?? false,
            sttProvider: nonEmpty(data.voice.config.stt?.provider),
            voicewakeEnabled: data.voicewake.get.enabled ?? false
        )
    }

    static func buildSpaces(
        projects: [ProjectSummary],
        customizations: [String: SpaceCustomization],
        sessions: [ChatSession]
    ) -> [SpaceItem] {
        var result: [SpaceItem] = []
        var seenIds = Set<String>()

        for project in projects {
            seenIds.insert(project.id)
            let custom = customizations[project.id]
            let sessionKeys = sessions.filter { $0.projectId == project.id }.map(\.key)
            let mergedKeys = Array(Set((custom?.linkedSessionKeys ?? []) + sessionKeys)).sorted()
            result.append(
                SpaceItem(
                    id: project.id,
                    title: project.label,
                    emoji: custom?.emoji ?? SpaceItem.defaultEmoji(for: project.label),
                    subtitle: custom?.subtitle ?? project.directory,
                    directory: project.directory,
                    systemPrompt: project.systemPrompt,
                    autoWorktree: project.autoWorktree,
                    detected: project.detected,
                    routineContexts: custom?.routineContexts ?? SpaceItem.defaultContexts(for: project.label),
                    metrics: custom?.metrics ?? defaultMetrics(for: project, sessionCount: mergedKeys.count),
                    checklist: custom?.checklist ?? [],
                    boundCronId: custom?.boundCronId,
                    linkedSessionKeys: mergedKeys,
                    isLocalOnly: false
                )
            )
        }

        for (projectId, custom) in customizations where !seenIds.contains(projectId) {
            result.append(localSpace(projectId: projectId, custom: custom))
        }

        return result.sorted { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
    }

    // MARK: - Private mappers

    private static func mapCronStatus(_ cron: MoltisAPI.FetchRoutinesQuery.Data.Cron) -> CronStatusSummary {
        let status = cron.status
        return CronStatusSummary(
            running: status.running ?? false,
            jobCount: status.jobCount ?? cron.list.count,
            enabledCount: status.enabledCount ?? cron.list.filter { $0.enabled == true }.count,
            nextRunAt: date(fromEpochMs: status.nextRunAtMs)
        )
    }

    private static func mapCronJobs(_ list: [MoltisAPI.FetchRoutinesQuery.Data.Cron.List]) -> [CronJobItem] {
        list.compactMap { job in
            guard let id = nonEmpty(job.id) else { return nil }
            return CronJobItem(
                id: id,
                name: nonEmpty(job.name) ?? "Scheduled job",
                enabled: job.enabled ?? false,
                deleteAfterRun: job.deleteAfterRun ?? false,
                sessionTarget: nonEmpty(job.sessionTarget),
                createdAt: date(fromEpochMs: job.createdAtMs),
                updatedAt: date(fromEpochMs: job.updatedAtMs)
            )
        }
    }

    private static func mapMcpServers(_ list: [MoltisAPI.FetchRoutinesQuery.Data.Mcp.List]) -> [McpServerSummary] {
        list.enumerated().map { idx, server in
            let name = nonEmpty(server.name) ?? "mcp-\(idx + 1)"
            return McpServerSummary(
                id: name,
                name: name,
                displayName: nonEmpty(server.displayName) ?? name,
                enabled: server.enabled ?? false,
                status: nonEmpty(server.status) ?? "unknown",
                transport: nonEmpty(server.transport),
                toolCount: server.toolCount ?? 0
            )
        }
    }

    private static func localSpace(projectId: String, custom: SpaceCustomization) -> SpaceItem {
        let title = nonEmpty(custom.subtitle) ?? "Personal Space"
        return SpaceItem(
            id: projectId,
            title: title,
            emoji: custom.emoji,
            subtitle: custom.subtitle,
            directory: nil,
            systemPrompt: nil,
            autoWorktree: false,
            detected: false,
            routineContexts: custom.routineContexts,
            metrics: custom.metrics,
            checklist: custom.checklist,
            boundCronId: custom.boundCronId,
            linkedSessionKeys: custom.linkedSessionKeys,
            isLocalOnly: true
        )
    }

    private static func defaultMetrics(for project: ProjectSummary, sessionCount: Int) -> [SpaceMetric] {
        var list = [
            SpaceMetric(label: "Chats", value: "\(sessionCount)", symbol: "bubble.left.and.bubble.right")
        ]
        if project.autoWorktree {
            list.append(SpaceMetric(label: "Worktree", value: "Auto", symbol: "arrow.triangle.branch"))
        } else if project.detected {
            list.append(SpaceMetric(label: "Repo", value: "Linked", symbol: "folder"))
        }
        return list
    }

    private static func nonEmpty(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }
}
