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
        let payload = try encodeJSONInput([
            "id": id,
            "patch": ["enabled": enabled]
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
        var object: [String: Any] = [
            "account_id": accountId,
            "identifier": identifier,
            "peer_id": peerId
        ]
        if let channelType, !channelType.isEmpty {
            object["type"] = channelType
        }
        let payload = try encodeJSONInput(object)
        let data = try await execute(
            MoltisAPI.ApproveChannelSenderMutation(input: payload),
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
        var object: [String: Any] = [
            "account_id": accountId,
            "identifier": identifier,
            "peer_id": peerId
        ]
        if let channelType, !channelType.isEmpty {
            object["type"] = channelType
        }
        let payload = try encodeJSONInput(object)
        let data = try await execute(
            MoltisAPI.DenyChannelSenderMutation(input: payload),
            operationName: "DenyChannelSender"
        )
        return data.channels.denySender.ok
    }

    func updateAgentIdentity(name: String, emoji: String, theme: String?) async throws -> Bool {
        var object: [String: Any] = [
            "name": name,
            "emoji": emoji
        ]
        if let theme, !theme.isEmpty {
            object["theme"] = theme
        }
        let payload = try encodeJSONInput(object)
        let data = try await execute(
            MoltisAPI.UpdateAgentIdentityMutation(input: payload),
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
        let payload = try encodeJSONInput([
            "provider": provider,
            "apiKey": apiKey
        ])
        let data = try await execute(
            MoltisAPI.SaveProviderKeyMutation(input: payload),
            operationName: "SaveProviderKey"
        )
        return data.providers.saveKey.ok
    }

    func setVoicewake(enabled: Bool) async throws -> Bool {
        let payload = try encodeJSONInput(["enabled": enabled])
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
        var object: [String: Any] = ["label": label]
        if let id, !id.isEmpty {
            object["id"] = id
        }
        if let directory, !directory.isEmpty {
            object["directory"] = directory
        }
        if let systemPrompt, !systemPrompt.isEmpty {
            object["system_prompt"] = systemPrompt
        }
        let payload = try encodeJSONInput(object)
        let data = try await execute(
            MoltisAPI.UpsertProjectMutation(input: payload),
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

    // MARK: - Helpers

    private func encodeJSONInput(_ object: [String: Any]) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: object)
        guard let encoded = String(data: data, encoding: .utf8) else {
            throw AuthError.serverError(0, "Failed to encode GraphQL JSON input")
        }
        return encoded
    }
}
