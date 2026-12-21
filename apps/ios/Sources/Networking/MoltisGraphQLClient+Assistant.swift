import Apollo
import ApolloAPI
import Foundation

extension MoltisGraphQLClient {
    // MARK: - Assistant Queries

    func fetchAssistantOverview() async throws -> AssistantOverviewSnapshot {
        let data = try await execute(
            MoltisAPI.FetchAssistantOverviewQuery(),
            operationName: "FetchAssistantOverview"
        )
        return AssistantModelMapper.mapOverview(data)
    }

    func fetchRoutines() async throws -> RoutinesSnapshot {
        let data = try await execute(
            MoltisAPI.FetchRoutinesQuery(),
            operationName: "FetchRoutines"
        )
        return AssistantModelMapper.mapRoutines(data)
    }

    func fetchSkills() async throws -> [SkillSummary] {
        let data = try await execute(
            MoltisAPI.FetchSkillsQuery(),
            operationName: "FetchSkills"
        )
        return AssistantModelMapper.mapSkills(data)
    }

    func fetchProjects() async throws -> [ProjectSummary] {
        let data = try await execute(
            MoltisAPI.FetchProjectsQuery(),
            operationName: "FetchProjects"
        )
        return AssistantModelMapper.mapProjects(data)
    }

    func fetchVoiceConfig() async throws -> VoiceSummary {
        let data = try await execute(
            MoltisAPI.FetchVoiceConfigQuery(),
            operationName: "FetchVoiceConfig"
        )
        return AssistantModelMapper.mapVoice(data)
    }

    // MARK: - Assistant Mutations

    func runCronJob(id: String) async throws -> Bool {
        let data = try await execute(
            MoltisAPI.RunCronJobMutation(id: id),
            operationName: "RunCronJob"
        )
        return data.cron.run.ok
    }

    func toggleCronJob(id: String, enabled: Bool) async throws -> Bool {
        let payload = MoltisAPI.JSON.object([
            "id": .string(id),
            "patch": .object(["enabled": .bool(enabled)])
        ])
        let data = try await execute(
            MoltisAPI.ToggleCronJobMutation(input: payload),
            operationName: "ToggleCronJob"
        )
        return data.cron.update.ok
    }

    func runHeartbeat() async throws -> Bool {
        let data = try await execute(
            MoltisAPI.RunHeartbeatMutation(),
            operationName: "RunHeartbeat"
        )
        return data.heartbeat.run.ok
    }

    func approveChannelSender(
        accountId: String,
        identifier: String,
        peerId: String,
        channelType: String?
    ) async throws -> Bool {
        var object: [String: MoltisAPI.JSON] = [
            "account_id": .string(accountId),
            "identifier": .string(identifier),
            "peer_id": .string(peerId)
        ]
        if let channelType, !channelType.isEmpty {
            object["type"] = .string(channelType)
        }
        let data = try await execute(
            MoltisAPI.ApproveChannelSenderMutation(input: .object(object)),
            operationName: "ApproveChannelSender"
        )
        return data.channels.approveSender.ok
    }

    func denyChannelSender(
        accountId: String,
        identifier: String,
        peerId: String,
        channelType: String?
    ) async throws -> Bool {
        var object: [String: MoltisAPI.JSON] = [
            "account_id": .string(accountId),
            "identifier": .string(identifier),
            "peer_id": .string(peerId)
        ]
        if let channelType, !channelType.isEmpty {
            object["type"] = .string(channelType)
        }
        let data = try await execute(
            MoltisAPI.DenyChannelSenderMutation(input: .object(object)),
            operationName: "DenyChannelSender"
        )
        return data.channels.denySender.ok
    }

    func updateAgentIdentity(name: String, emoji: String, theme: String?) async throws -> Bool {
        var object: [String: MoltisAPI.JSON] = [
            "name": .string(name),
            "emoji": .string(emoji)
        ]
        if let theme, !theme.isEmpty {
            object["theme"] = .string(theme)
        }
        return try await updateAgentIdentity(input: .object(object))
    }

    func updateAgentIdentity(input: MoltisAPI.JSON) async throws -> Bool {
        let data = try await execute(
            MoltisAPI.UpdateAgentIdentityMutation(input: input),
            operationName: "UpdateAgentIdentity"
        )
        return data.agents.updateIdentity.ok
    }

    func updateAgentSoul(_ soul: String) async throws -> Bool {
        let data = try await execute(
            MoltisAPI.UpdateAgentSoulMutation(soul: soul),
            operationName: "UpdateAgentSoul"
        )
        return data.agents.updateSoul.ok
    }

    func saveProviderKey(provider: String, apiKey: String) async throws -> Bool {
        let payload = MoltisAPI.JSON.object([
            "provider": .string(provider),
            "apiKey": .string(apiKey)
        ])
        let data = try await execute(
            MoltisAPI.SaveProviderKeyMutation(input: payload),
            operationName: "SaveProviderKey"
        )
        return data.providers.saveKey.ok
    }

    func setVoicewake(enabled: Bool) async throws -> Bool {
        let payload = MoltisAPI.JSON.object(["enabled": .bool(enabled)])
        let data = try await execute(
            MoltisAPI.SetVoicewakeMutation(input: payload),
            operationName: "SetVoicewake"
        )
        return data.voicewake.set.ok
    }

    func upsertProject(
        id: String?,
        label: String,
        directory: String?,
        systemPrompt: String?
    ) async throws -> Bool {
        var object: [String: MoltisAPI.JSON] = ["label": .string(label)]
        if let id, !id.isEmpty {
            object["id"] = .string(id)
        }
        if let directory, !directory.isEmpty {
            object["directory"] = .string(directory)
        }
        if let systemPrompt, !systemPrompt.isEmpty {
            object["system_prompt"] = .string(systemPrompt)
        }
        let data = try await execute(
            MoltisAPI.UpsertProjectMutation(input: .object(object)),
            operationName: "UpsertProject"
        )
        return data.projects.upsert.ok
    }

    func setTalkMode(_ mode: String) async throws -> Bool {
        let data = try await execute(
            MoltisAPI.SetTalkModeMutation(mode: mode),
            operationName: "SetTalkMode"
        )
        return data.system.talkMode.ok
    }
}
