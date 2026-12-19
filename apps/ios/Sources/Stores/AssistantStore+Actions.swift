import Foundation

// MARK: - Routine, channel, persona & Space mutations

extension AssistantStore {
    @discardableResult
    func runCron(id: String) async -> Bool {
        if isDemoMode { return demoRunCron(id: id) }
        guard let client = connectionStore?.graphqlClient else { return false }
        return await performAction(token: "cron-run-\(id)", errorPrefix: "Could not run cron job") {
            let ok = try await client.runCronJob(id: id)
            if ok {
                statusMessage = "Triggered scheduled routine."
                await refreshRoutines()
            }
            return ok
        }
    }

    @discardableResult
    func toggleCron(id: String, enabled: Bool) async -> Bool {
        if isDemoMode { return demoToggleCron(id: id, enabled: enabled) }
        guard let client = connectionStore?.graphqlClient else { return false }
        if let index = cronJobs.firstIndex(where: { $0.id == id }) {
            cronJobs[index].enabled = enabled
        }
        let ok = await performAction(token: "cron-toggle-\(id)", errorPrefix: "Could not update routine") {
            let result = try await client.toggleCronJob(id: id, enabled: enabled)
            if result { statusMessage = enabled ? "Routine enabled." : "Routine paused." }
            return result
        }
        await refreshRoutines()
        return ok
    }

    @discardableResult
    func runHeartbeat() async -> Bool {
        if isDemoMode { return demoRunHeartbeat() }
        guard let client = connectionStore?.graphqlClient else { return false }
        return await performAction(token: "heartbeat-run", errorPrefix: "Could not run heartbeat") {
            let ok = try await client.runHeartbeat()
            if ok {
                statusMessage = "Heartbeat check triggered."
                await refreshOverview()
            }
            return ok
        }
    }

    @discardableResult
    func approveSender(_ sender: PendingChannelSender) async -> Bool { await resolveSender(sender, approve: true) }

    @discardableResult
    func denySender(_ sender: PendingChannelSender) async -> Bool { await resolveSender(sender, approve: false) }

    @discardableResult
    func updateIdentity(name: String, emoji: String, theme: String?) async -> Bool {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedEmoji = emoji.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedName.isEmpty else {
            errorMessage = "Assistant name cannot be empty."
            return false
        }
        if isDemoMode { return demoUpdateIdentity(name: trimmedName, emoji: trimmedEmoji, theme: theme) }
        guard let client = connectionStore?.graphqlClient else { return false }
        return await performAction(token: "identity-save", errorPrefix: "Could not save identity") {
            let finalEmoji = trimmedEmoji.isEmpty ? "🤖" : trimmedEmoji
            let ok = try await client.updateAgentIdentity(name: trimmedName, emoji: finalEmoji, theme: theme)
            if ok {
                identity = AgentIdentitySummary(name: trimmedName, emoji: finalEmoji, theme: theme)
                connectionStore?.agentName = identity.name
                connectionStore?.agentEmoji = identity.emoji
                statusMessage = "Updated persona identity."
                persistCache()
            }
            return ok
        }
    }

    @discardableResult
    func updateSoul(_ soul: String) async -> Bool {
        if isDemoMode { return demoUpdateSoul(soul) }
        guard let client = connectionStore?.graphqlClient else { return false }
        return await performAction(token: "soul-save", errorPrefix: "Could not save SOUL.md") {
            let ok = try await client.updateAgentSoul(soul)
            if ok {
                soulText = soul
                statusMessage = "Saved SOUL.md personality."
                persistCache()
            }
            return ok
        }
    }

    @discardableResult
    func saveProviderKey(provider: String, apiKey: String) async -> Bool {
        if isDemoMode { return demoSaveProviderKey(provider: provider) }
        guard let client = connectionStore?.graphqlClient else { return false }
        return await performAction(token: "provider-key-\(provider)", errorPrefix: "Could not save provider key") {
            let ok = try await client.saveProviderKey(provider: provider, apiKey: apiKey)
            if ok { statusMessage = "Saved \(provider) API key." }
            return ok
        }
    }

    @discardableResult
    func setVoicewake(enabled: Bool) async -> Bool {
        if isDemoMode { return demoSetVoicewake(enabled: enabled) }
        guard let client = connectionStore?.graphqlClient else { return false }
        voice.voicewakeEnabled = enabled
        let ok = await performAction(token: "voicewake-set", errorPrefix: "Could not update voice wake") {
            let result = try await client.setVoicewake(enabled: enabled)
            if result {
                statusMessage = enabled ? "Voice wake enabled." : "Voice wake disabled."
                persistCache()
            }
            return result
        }
        if !ok { await refreshVoiceConfig() }
        return ok
    }

    func setTalkMode(_ mode: String) async {
        guard !isDemoMode, connectionStore?.state.isConnected == true,
              let client = connectionStore?.graphqlClient else { return }
        do {
            _ = try await client.setTalkMode(mode)
        } catch {
            logger.debug("Talk mode sync skipped: \(error.localizedDescription)")
        }
    }

    // MARK: - Living Spaces customization

    func toggleChecklistItem(spaceId: String, itemId: UUID) {
        var custom = customization(for: spaceId)
        guard let index = custom.checklist.firstIndex(where: { $0.id == itemId }) else { return }
        custom.checklist[index].isCompleted.toggle()
        saveCustomization(custom)
    }

    func addChecklistItem(spaceId: String, title: String) {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        var custom = customization(for: spaceId)
        custom.checklist.append(SpaceChecklistItem(title: trimmed))
        saveCustomization(custom)
    }

    func removeChecklistItem(spaceId: String, itemId: UUID) {
        var custom = customization(for: spaceId)
        custom.checklist.removeAll { $0.id == itemId }
        saveCustomization(custom)
    }

    func upsertSpaceMetric(spaceId: String, metric: SpaceMetric) {
        var custom = customization(for: spaceId)
        if let index = custom.metrics.firstIndex(where: { $0.id == metric.id }) {
            custom.metrics[index] = metric
        } else {
            custom.metrics.append(metric)
        }
        saveCustomization(custom)
    }

    func removeSpaceMetric(spaceId: String, metricId: UUID) {
        var custom = customization(for: spaceId)
        custom.metrics.removeAll { $0.id == metricId }
        saveCustomization(custom)
    }

    func updateSpaceCustomization(
        spaceId: String,
        emoji: String,
        subtitle: String?,
        routineContexts: [SpaceRoutineContext],
        boundCronId: String?
    ) {
        var custom = customization(for: spaceId)
        let trimmedEmoji = emoji.trimmingCharacters(in: .whitespacesAndNewlines)
        custom.emoji = trimmedEmoji.isEmpty ? custom.emoji : trimmedEmoji
        custom.subtitle = subtitle?.trimmingCharacters(in: .whitespacesAndNewlines)
        let sanitized = routineContexts.filter { $0 != .all }
        custom.routineContexts = sanitized.isEmpty ? [.work] : sanitized
        custom.boundCronId = boundCronId
        saveCustomization(custom)
    }

    @discardableResult
    func createSpaceByChatting(
        title: String,
        emoji: String,
        goal: String,
        routineContexts: [SpaceRoutineContext],
        directory: String? = nil,
        starterChecklist: [String] = []
    ) async -> (space: SpaceItem, sessionKey: String?) {
        let finalTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTitle = finalTitle.isEmpty ? "New Space" : finalTitle
        let trimmedGoal = goal.trimmingCharacters(in: .whitespacesAndNewlines)
        let projectId = makeUniqueSpaceId(from: resolvedTitle)
        let systemPrompt = trimmedGoal.isEmpty ? nil : "Space goal: \(trimmedGoal)"

        await syncProjectIfConnected(
            id: projectId, label: resolvedTitle, directory: directory, systemPrompt: systemPrompt
        )
        let sessionKey = await startSpaceSessionIfConnected(
            projectId: projectId, title: resolvedTitle, goal: trimmedGoal
        )
        let checklistItems = starterChecklist
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .map { SpaceChecklistItem(title: $0) }
        let tags = routineContexts.filter { $0 != .all }
        let custom = SpaceCustomization(
            projectId: projectId,
            emoji: emoji.isEmpty ? SpaceItem.defaultEmoji(for: resolvedTitle) : emoji,
            subtitle: trimmedGoal.isEmpty ? directory : trimmedGoal,
            routineContexts: tags.isEmpty ? SpaceItem.defaultContexts(for: resolvedTitle) : tags,
            metrics: [
                SpaceMetric(label: "Tasks", value: "\(checklistItems.count)", symbol: "checklist"),
                SpaceMetric(label: "Chats", value: sessionKey == nil ? "0" : "1", symbol: "bubble.left")
            ],
            checklist: checklistItems,
            boundCronId: nil,
            linkedSessionKeys: sessionKey.map { [$0] } ?? []
        )
        saveCustomization(custom)
        persistCache()

        let created = spaces.first(where: { $0.id == projectId }) ?? SpaceItem(
            id: projectId, title: resolvedTitle, emoji: custom.emoji, subtitle: custom.subtitle,
            directory: directory, systemPrompt: systemPrompt, autoWorktree: false, detected: false,
            routineContexts: custom.routineContexts, metrics: custom.metrics, checklist: custom.checklist,
            boundCronId: nil, linkedSessionKeys: custom.linkedSessionKeys, isLocalOnly: false
        )
        return (created, sessionKey)
    }

    func openSpaceChat(space: SpaceItem, prompt: String? = nil) async -> String? {
        guard let connectionStore else { return nil }
        let targetKey: String
        let createdNewSession: Bool
        if let existing = space.linkedSessionKeys.first {
            targetKey = existing
            createdNewSession = false
        } else if let created = await connectionStore.sessionStore.createSession() {
            targetKey = created
            createdNewSession = true
            var custom = customization(for: space.id)
            if !custom.linkedSessionKeys.contains(created) {
                custom.linkedSessionKeys.append(created)
                saveCustomization(custom)
            }
        } else {
            return nil
        }

        if connectionStore.state.isConnected {
            await connectionStore.chatStore.switchSession(key: targetKey)
            let alreadyAssigned = connectionStore.sessionStore.sessions
                .first(where: { $0.key == targetKey })?.projectId == space.id
            let needsProject = createdNewSession || !alreadyAssigned
            if needsProject, connectionStore.canOrganizeChats {
                await connectionStore.sessionStore.organize(targetKey, project: space.id)
            }
            if let prompt, !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                connectionStore.chatStore.draftMessage = prompt
            }
        }
        return targetKey
    }

    // MARK: - Private helpers

    private func performAction(
        token: String,
        errorPrefix: String,
        work: () async throws -> Bool
    ) async -> Bool {
        actionInFlight.insert(token)
        defer { actionInFlight.remove(token) }
        do {
            let ok = try await work()
            if ok { errorMessage = nil }
            return ok
        } catch {
            errorMessage = "\(errorPrefix): \(error.localizedDescription)"
            return false
        }
    }

    private func resolveSender(_ sender: PendingChannelSender, approve: Bool) async -> Bool {
        if isDemoMode { return demoResolveSender(sender, approve: approve) }
        guard let client = connectionStore?.graphqlClient else { return false }
        let accountId = sender.accountId ?? channels.first?.accountId ?? ""
        let channelType = sender.channelType ?? channels.first?.type
        let token = approve ? "sender-approve-\(sender.id)" : "sender-deny-\(sender.id)"
        let prefix = approve ? "Could not approve sender" : "Could not deny sender"
        return await performAction(token: token, errorPrefix: prefix) {
            let ok = approve
                ? try await client.approveChannelSender(
                    accountId: accountId, identifier: sender.identifierForApproval,
                    peerId: sender.peerId, channelType: channelType
                )
                : try await client.denyChannelSender(
                    accountId: accountId, identifier: sender.identifierForApproval,
                    peerId: sender.peerId, channelType: channelType
                )
            if ok {
                statusMessage = approve ? "Approved \(sender.displayName)." : "Denied \(sender.displayName)."
                pendingSenders.removeAll { $0.id == sender.id }
                await refreshRoutines()
            }
            return ok
        }
    }

    private func makeUniqueSpaceId(from title: String) -> String {
        let slug = title.lowercased()
            .replacingOccurrences(of: "[^a-z0-9]+", with: "-", options: .regularExpression)
            .trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        let base = slug.isEmpty ? "space" : slug
        let existingIds = Set(projects.map(\.id))
            .union(customizations.keys)
            .union(spaces.map(\.id))
        if !existingIds.contains(base) && !slug.isEmpty {
            return base
        }
        var candidate = "\(base)-\(UUID().uuidString.prefix(6).lowercased())"
        while existingIds.contains(candidate) {
            candidate = "\(base)-\(UUID().uuidString.prefix(6).lowercased())"
        }
        return candidate
    }

    private func syncProjectIfConnected(
        id: String, label: String, directory: String?, systemPrompt: String?
    ) async {
        if !isDemoMode, connectionStore?.state.isConnected == true, let client = connectionStore?.graphqlClient {
            do {
                _ = try await client.upsertProject(
                    id: id, label: label, directory: directory, systemPrompt: systemPrompt
                )
                await refreshSpaces()
            } catch {
                logger.debug("Project upsert fell back to local space: \(error.localizedDescription)")
            }
        }
        if !projects.contains(where: { $0.id == id }) {
            projects.append(
                ProjectSummary(
                    id: id, label: label, directory: directory,
                    systemPrompt: systemPrompt, autoWorktree: false, detected: false
                )
            )
        }
    }

    private func startSpaceSessionIfConnected(
        projectId: String, title: String, goal: String
    ) async -> String? {
        guard let connectionStore, connectionStore.state.isConnected,
              let key = await connectionStore.sessionStore.createSession() else { return nil }
        await connectionStore.chatStore.switchSession(key: key)
        if connectionStore.canOrganizeChats {
            await connectionStore.sessionStore.organize(key, project: projectId)
        }
        if !goal.isEmpty {
            connectionStore.chatStore.draftMessage = "Set up my \"\(title)\" space: \(goal)"
            await connectionStore.chatStore.sendMessage()
        }
        return key
    }

    private func customization(for spaceId: String) -> SpaceCustomization {
        if let existing = customizations[spaceId] { return existing }
        let existingSpace = spaces.first { $0.id == spaceId }
        return SpaceCustomization(
            projectId: spaceId,
            emoji: existingSpace?.emoji ?? "✨",
            subtitle: existingSpace?.subtitle,
            routineContexts: existingSpace?.routineContexts ?? [.work],
            metrics: existingSpace?.metrics ?? [],
            checklist: existingSpace?.checklist ?? [],
            boundCronId: existingSpace?.boundCronId,
            linkedSessionKeys: existingSpace?.linkedSessionKeys ?? []
        )
    }

    private func saveCustomization(_ custom: SpaceCustomization) {
        customizations[custom.projectId] = custom
        persistCustomizations()
        rebuildSpaces()
    }
}
