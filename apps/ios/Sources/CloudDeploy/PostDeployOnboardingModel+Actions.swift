import Foundation
import Security

extension PostDeployOnboardingModel {
    // MARK: - Step 1: Passkey & Password Actions

    /// Replaces the server's admin password via an ephemeral cookie session:
    /// `POST /api/auth/login` -> `POST /api/auth/password/change` -> `POST /api/auth/logout`.
    func changeServerPassword(
        currentPassword: String,
        newPassword: String,
        confirmPassword: String
    ) async -> Bool {
        errorMessage = nil
        let current = currentPassword.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !current.isEmpty else {
            errorMessage = "Enter the current server password."
            return false
        }
        guard newPassword.count >= 12 else {
            errorMessage = "New password must be at least 12 characters."
            return false
        }
        guard newPassword == confirmPassword else {
            errorMessage = "Passwords do not match."
            return false
        }

        isBusy = true
        defer { isBusy = false }

        let config = URLSessionConfiguration.ephemeral
        config.httpCookieAcceptPolicy = .always
        config.httpShouldSetCookies = true
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }

        do {
            try await postAuthJSON(session: session, path: "api/auth/login", body: ["password": current])
            let changeResp = try await postAuthJSON(
                session: session,
                path: "api/auth/password/change",
                body: ["current_password": current, "new_password": newPassword]
            )
            _ = try? await postAuthJSON(session: session, path: "api/auth/logout", body: [:])

            if let recovery = changeResp["recovery_key"] as? String, !recovery.isEmpty {
                vaultRecoveryKey = recovery
            }
            customPasswordSaved = true
            bootstrapPassword = nil
            await refreshAuthStatus()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }

    // MARK: - Step 2: Identity & Timezone

    func saveIdentityAndContinue(authManager: AuthManager) async {
        guard step == .identity, !isBusy else { return }
        errorMessage = nil
        isBusy = true
        defer { isBusy = false }

        do {
            try await saveIdentity(authManager: authManager)
            goNext()
        } catch let error as URLError where error.code == .timedOut {
            errorMessage = "The server didn’t confirm the save. Check your connection and tap Save & Continue again."
        } catch {
            reportStepError(error)
        }
    }

    // MARK: - Step 4: Voice Providers

    func saveVoiceProvider(
        provider: OnboardingVoiceProvider,
        apiKey: String,
        baseURL: String = ""
    ) async -> Bool {
        errorMessage = nil
        let trimmedKey = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedBase = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)

        if provider.isCloud && trimmedKey.isEmpty && trimmedBase.isEmpty {
            errorMessage = "Enter an API key for \(provider.displayName)."
            return false
        }

        isBusy = true
        defer { isBusy = false }

        do {
            try await ensureWSConnected()
            try await persistVoiceCredentials(provider: provider, apiKey: trimmedKey, baseURL: trimmedBase)
            await enableVoiceProviderAndCounterpart(provider)
            voiceStatuses[provider.id] = OnboardingVoiceLiveStatus(available: true, enabled: true, keySource: nil)
            await refreshVoiceProviders()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }

    // MARK: - Step 5: Channels

    func addChannel(
        type: OnboardingChannelType,
        accountID: String,
        config: [String: Any],
        advancedJSON: String = ""
    ) async -> Bool {
        errorMessage = nil
        let trimmedAccount = accountID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedAccount.isEmpty else {
            errorMessage = "Enter an account ID for \(type.displayName)."
            return false
        }

        guard let mergedConfig = mergeAdvancedConfig(base: config, rawJSON: advancedJSON) else {
            errorMessage = "Advanced Config JSON must be a valid JSON object."
            return false
        }

        isBusy = true
        defer { isBusy = false }

        do {
            try await ensureWSConnected()
            _ = try await wsClient.send(
                method: "channels.add",
                params: [
                    "type": AnyCodable(type.rawValue),
                    "account_id": AnyCodable(trimmedAccount),
                    "config": AnyCodable(mergedConfig)
                ]
            )
            let item = OnboardingConnectedChannel(
                id: "\(type.rawValue):\(trimmedAccount)",
                type: type,
                accountID: trimmedAccount
            )
            if !connectedChannels.contains(item) {
                connectedChannels.append(item)
            }
            await refreshChannels()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }

    func openWebChannelsPage() async {
        let url = server.baseURL.appendingPathComponent("channels")
        await presentWebSession(url: url, ephemeral: false)
        await refreshChannels()
    }

    /// Generates a 32-char random hex webhook secret for Microsoft Teams.
    static func randomWebhookSecretHex() -> String {
        var bytes = [UInt8](repeating: 0, count: 16)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    // MARK: - Step 6: Finish & Starter Routine

    func finishOnboarding(authManager: AuthManager) async -> Bool {
        errorMessage = nil
        isBusy = true
        defer { isBusy = false }

        do {
            if !identitySaved {
                try await saveIdentity(authManager: authManager)
            }
            if enableMorningBrief {
                try await saveMorningBriefCron()
            }
            bootstrapPassword = nil
            authManager.switchServer(server)
            cleanup()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }
}

extension PostDeployOnboardingModel {
    private func saveIdentity(authManager: AuthManager) async throws {
        // The app may have been suspended during sign-in. Use a bounded request
        // with the paired key even if the old socket still reports connected.
        let input = identityPayload()
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForResource = 15
        let session = URLSession(configuration: configuration)
        defer { session.invalidateAndCancel() }
        let client = MoltisGraphQLClient()
        await client.configure(server: server, httpClient: session)
        guard try await client.updateAgentIdentity(input: .object(input.mapValues(MoltisAPI.JSON.string))) else {
            throw AuthError.serverError(0, "The server didn’t save your identity. Please try again.")
        }
        authManager.updateServerEmoji(input["emoji"], for: server.id)
        identitySaved = true
    }

    func identityPayload() -> [String: String] {
        let trimmedAgent = assistantName.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalAgent = trimmedAgent.isEmpty ? "Moltis" : trimmedAgent
        let trimmedUser = userName.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTheme = assistantTheme.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalTimezone = userTimezone.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? detectedTimezoneID
            : userTimezone

        var input = [
            "name": finalAgent,
            "emoji": assistantEmoji,
            "theme": trimmedTheme,
            "user_timezone": finalTimezone
        ]
        if !trimmedUser.isEmpty {
            input["user_name"] = trimmedUser
        }
        return input
    }
}

private extension PostDeployOnboardingModel {
    func persistVoiceCredentials(
        provider: OnboardingVoiceProvider,
        apiKey: String,
        baseURL: String
    ) async throws {
        if !apiKey.isEmpty {
            var params: [String: AnyCodable] = [
                "provider": AnyCodable(provider.id),
                "api_key": AnyCodable(apiKey)
            ]
            if !baseURL.isEmpty { params["baseUrl"] = AnyCodable(baseURL) }
            _ = try await wsClient.send(method: "voice.config.save_key", params: params)
        } else if !baseURL.isEmpty {
            _ = try await wsClient.send(
                method: "voice.config.save_settings",
                params: ["provider": AnyCodable(provider.id), "baseUrl": AnyCodable(baseURL)]
            )
        }
    }

    func enableVoiceProviderAndCounterpart(_ provider: OnboardingVoiceProvider) async {
        _ = try? await wsClient.send(
            method: "voice.provider.toggle",
            params: [
                "provider": AnyCodable(provider.id),
                "enabled": AnyCodable(true),
                "type": AnyCodable(provider.kind.rawValue)
            ]
        )
        if let counterpart = provider.counterpartID {
            let counterpartType: OnboardingVoiceKind = provider.kind == .tts ? .stt : .tts
            _ = try? await wsClient.send(
                method: "voice.provider.toggle",
                params: [
                    "provider": AnyCodable(counterpart),
                    "enabled": AnyCodable(true),
                    "type": AnyCodable(counterpartType.rawValue)
                ]
            )
        }
    }

    func mergeAdvancedConfig(base: [String: Any], rawJSON: String) -> [String: Any]? {
        let trimmed = rawJSON.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return base }
        guard let data = trimmed.data(using: .utf8),
              let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        var merged = base
        for (key, value) in parsed {
            merged[key] = value
        }
        return merged
    }
}
