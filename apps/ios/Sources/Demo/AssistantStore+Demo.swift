import Foundation

extension AssistantStore {
    var isDemoMode: Bool {
        connectionStore?.isDemoMode == true
    }

    func seedDemo(now: Date = Date()) {
        activeServerKey = "demo"
        identity = DemoFixtures.identity
        usage = DemoFixtures.usage
        memory = DemoFixtures.memory
        heartbeat = DemoFixtures.heartbeat
        cronStatus = DemoFixtures.makeCronStatus(now: now)
        cronJobs = DemoFixtures.makeCronJobs(now: now)
        channels = DemoFixtures.makeChannels()
        pendingSenders = DemoFixtures.makePendingSenders(now: now)
        mcpServers = DemoFixtures.makeMcpServers()
        skills = DemoFixtures.makeSkills()
        projects = DemoFixtures.makeProjects()
        voice = DemoFixtures.voice
        soulText = DemoFixtures.soulText
        soulLoaded = true
        isLoadingSoul = false
        soulLoadError = nil
        customizations = DemoFixtures.makeSpaceCustomizations()
        statusMessage = nil
        errorMessage = nil
        lastRefreshed = now
        restrictedCapabilities = false
        actionInFlight = []
        rebuildSpaces()
    }

    func demoRunCron(id: String) -> Bool {
        if let idx = cronJobs.firstIndex(where: { $0.id == id }) {
            cronJobs[idx].updatedAt = Date()
        }
        errorMessage = nil
        statusMessage = "Triggered routine (Demo Mode)."
        return true
    }

    func demoToggleCron(id: String, enabled: Bool) -> Bool {
        if let idx = cronJobs.firstIndex(where: { $0.id == id }) {
            cronJobs[idx].enabled = enabled
            cronJobs[idx].updatedAt = Date()
        }
        let enabledCount = cronJobs.filter(\.enabled).count
        cronStatus = CronStatusSummary(
            running: enabledCount > 0,
            jobCount: cronJobs.count,
            enabledCount: enabledCount,
            nextRunAt: enabledCount > 0 ? Date().addingTimeInterval(3_600) : nil
        )
        errorMessage = nil
        statusMessage = enabled ? "Routine enabled (Demo Mode)." : "Routine paused (Demo Mode)."
        return true
    }

    func demoRunHeartbeat() -> Bool {
        errorMessage = nil
        lastRefreshed = Date()
        statusMessage = "Heartbeat check triggered (Demo Mode)."
        return true
    }

    func demoResolveSender(_ sender: PendingChannelSender, approve: Bool) -> Bool {
        pendingSenders.removeAll { $0.id == sender.id }
        errorMessage = nil
        statusMessage = approve
            ? "Approved \(sender.displayName) (Demo Mode)."
            : "Denied \(sender.displayName) (Demo Mode)."
        return true
    }

    func demoUpdateIdentity(name: String, emoji: String, theme: String?) -> Bool {
        let finalEmoji = emoji.isEmpty ? "🤖" : emoji
        identity = AgentIdentitySummary(name: name, emoji: finalEmoji, theme: theme)
        connectionStore?.agentName = identity.name
        connectionStore?.agentEmoji = identity.emoji
        errorMessage = nil
        statusMessage = "Updated persona identity (Demo Mode)."
        return true
    }

    func demoUpdateSoul(_ soul: String) -> Bool {
        soulText = soul
        soulLoaded = true
        errorMessage = nil
        statusMessage = "Saved SOUL.md (Demo Mode)."
        return true
    }

    func demoSaveProviderKey(provider: String) -> Bool {
        errorMessage = nil
        statusMessage = "\(provider) keys aren't stored in Demo Mode."
        return true
    }

    func demoSetVoicewake(enabled: Bool) -> Bool {
        voice.voicewakeEnabled = enabled
        errorMessage = nil
        statusMessage = enabled ? "Voice wake enabled (Demo Mode)." : "Voice wake disabled (Demo Mode)."
        return true
    }
}
