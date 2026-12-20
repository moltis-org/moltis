import AuthenticationServices
import Foundation
import Security

extension PostDeployOnboardingModel {
    // MARK: - Step 1: Passkey & Password Actions

    /// Opens the server's HTTPS security settings inside `ASWebAuthenticationSession`
    /// so Safari WebAuthn can register a Face ID / iCloud Keychain passkey for this domain.
    func openPasskeySetupInSafari() async {
        let targetURL = server.baseURL.appendingPathComponent("settings/security")
        passkeySetupVisited = true
        await presentWebSession(url: targetURL, ephemeral: false)
        await refreshAuthStatus()
    }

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
            errorMessage = error.localizedDescription
            return false
        }
    }

    // MARK: - Step 2: Identity & Timezone

    func saveIdentityAndContinue(authManager: AuthManager) async {
        errorMessage = nil
        isBusy = true
        defer { isBusy = false }

        do {
            try await sendIdentityUpdate(input: identityPayload())
            authManager.updateServerEmoji(assistantEmoji, for: server.id)
            identitySaved = true
            goNext()
        } catch {
            errorMessage = error.localizedDescription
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
            errorMessage = error.localizedDescription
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
            errorMessage = error.localizedDescription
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
                try? await sendIdentityUpdate(input: identityPayload())
                authManager.updateServerEmoji(assistantEmoji, for: server.id)
            }
            if enableMorningBrief {
                try await saveMorningBriefCron()
            }
            bootstrapPassword = nil
            authManager.switchServer(server)
            cleanup()
            return true
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }
}

private extension PostDeployOnboardingModel {
    func identityPayload() -> [String: Any] {
        let trimmedAgent = assistantName.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalAgent = trimmedAgent.isEmpty ? "Moltis" : trimmedAgent
        let trimmedUser = userName.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTheme = assistantTheme.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalTimezone = userTimezone.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? detectedTimezoneID
            : userTimezone

        var input: [String: Any] = [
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
