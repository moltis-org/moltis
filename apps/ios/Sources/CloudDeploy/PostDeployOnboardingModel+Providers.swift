import AuthenticationServices
import Foundation

extension PostDeployOnboardingModel {
    // MARK: - Step 3: Language Models & Memberships

    func saveProviderAPIKey(
        provider: OnboardingLLMProvider,
        apiKey: String,
        baseURL: String = "",
        model: String = ""
    ) async -> Bool {
        errorMessage = nil
        let trimmedKey = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedKey.isEmpty else {
            errorMessage = "Enter an API key for \(provider.displayName)."
            return false
        }

        isBusy = true
        defer { isBusy = false }

        let trimmedBase = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedModel = model.trimmingCharacters(in: .whitespacesAndNewlines)

        do {
            if provider.authMode == .copilotEnterprise, !trimmedBase.isEmpty {
                try await submitCustomEndpoint(baseURL: trimmedBase, apiKey: trimmedKey, model: trimmedModel)
            } else {
                try await submitKnownProviderKey(
                    providerID: provider.serverProviderID,
                    apiKey: trimmedKey,
                    baseURL: trimmedBase,
                    model: trimmedModel
                )
            }
            configuredProviders.insert(provider.serverProviderID)
            await refreshProviders()
            await refreshVoiceProviders()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }

    func saveCustomProvider(baseURL: String, apiKey: String, model: String) async -> Bool {
        errorMessage = nil
        let trimmedBase = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedKey = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedModel = model.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedBase.isEmpty else {
            errorMessage = "Enter a base URL (e.g. https://api.example.com/v1)."
            return false
        }
        guard !trimmedKey.isEmpty else {
            errorMessage = "Enter an API key for the custom endpoint."
            return false
        }

        isBusy = true
        defer { isBusy = false }

        do {
            try await submitCustomEndpoint(baseURL: trimmedBase, apiKey: trimmedKey, model: trimmedModel)
            await refreshProviders()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }

    func startProviderOAuth(provider: OnboardingLLMProvider) async {
        errorMessage = nil
        isBusy = true
        defer { isBusy = false }

        do {
            try await ensureWSConnected()
            let resp = try await wsClient.send(
                method: "providers.oauth.start",
                params: ["provider": AnyCodable(provider.serverProviderID)]
            )
            let payload = resp.payload?.value as? [String: Any] ?? [:]
            if payload["alreadyAuthenticated"] as? Bool == true {
                configuredProviders.insert(provider.serverProviderID)
                await refreshProviders()
                return
            }

            oauthState = OnboardingOAuthState(
                providerID: provider.id,
                serverProviderID: provider.serverProviderID,
                isDeviceFlow: payload["deviceFlow"] as? Bool == true,
                userCode: payload["userCode"] as? String,
                verificationURI: payload["verificationUri"] as? String,
                verificationURIComplete: payload["verificationUriComplete"] as? String,
                authURL: payload["authUrl"] as? String
            )
            beginOAuthStatusPolling(for: provider.serverProviderID)
        } catch {
            reportStepError(error)
        }
    }

    func openOAuthVerificationPage() async {
        guard let oauth = oauthState else { return }
        let raw = oauth.verificationURIComplete ?? oauth.verificationURI ?? oauth.authURL
        guard let raw, let url = URL(string: raw) else { return }
        await presentWebSession(url: url, ephemeral: false)
        await checkOAuthStatusOnce(serverProviderID: oauth.serverProviderID)
    }

    func completeProviderOAuth(callback: String) async -> Bool {
        guard let oauth = oauthState else { return false }
        let trimmed = callback.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            errorMessage = "Paste the redirect URL or authorization code."
            return false
        }
        errorMessage = nil
        isBusy = true
        defer { isBusy = false }

        do {
            try await ensureWSConnected()
            _ = try await wsClient.send(
                method: "providers.oauth.complete",
                params: [
                    "provider": AnyCodable(oauth.serverProviderID),
                    "callback": AnyCodable(trimmed)
                ]
            )
            cancelOAuth()
            configuredProviders.insert(oauth.serverProviderID)
            await refreshProviders()
            return true
        } catch {
            reportStepError(error)
            return false
        }
    }

    func cancelOAuth() {
        oauthPollTask?.cancel()
        oauthPollTask = nil
        oauthState = nil
    }

    // MARK: - Internal Transport Helpers

    func ensureWSConnected() async throws {
        let state = await wsClient.state
        if state.isConnected { return }
        _ = try await wsClient.connect(to: server, autoReconnect: true)
    }

    func saveMorningBriefCron() async throws {
        let tz = userTimezone.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? detectedTimezoneID
            : userTimezone
        let cronInput: [String: Any] = [
            "name": "Morning Brief",
            "enabled": true,
            "sessionTarget": "isolated",
            "schedule": [
                "kind": "cron",
                "expr": "0 8 * * *",
                "tz": tz
            ],
            "payload": [
                "kind": "agentTurn",
                "message": "Prepare a concise Morning Brief summarizing today's priorities and open follow-ups."
            ]
        ]
        var rpcParams: [String: AnyCodable] = [:]
        for (key, value) in cronInput {
            rpcParams[key] = AnyCodable(value)
        }
        _ = try await callRPCOrGraphQL(
            rpcMethod: "cron.add",
            rpcParams: rpcParams,
            graphqlQuery: "mutation AddCron($input: JSON!) { cron { add(input: $input) { ok } } }",
            graphqlInput: cronInput
        )
    }

    @discardableResult
    func postAuthJSON(
        session: URLSession,
        path: String,
        body: [String: Any]
    ) async throws -> [String: Any] {
        var request = URLRequest(url: server.baseURL.appendingPathComponent(path))
        request.httpMethod = "POST"
        request.timeoutInterval = 15
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw AuthError.invalidURL
        }
        guard (200..<300).contains(http.statusCode) else {
            let text = String(data: data, encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? "HTTP \(http.statusCode)"
            throw AuthError.serverError(http.statusCode, text)
        }
        return (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    @discardableResult
    func presentWebSession(url: URL, ephemeral: Bool) async -> URL? {
        guard !Task.isCancelled, webAuthSession == nil else { return nil }
        return await withCheckedContinuation { continuation in
            webAuthContinuation = continuation
            let anchor = OnboardingWebAuthAnchor()
            self.webAuthAnchor = anchor
            let session = ASWebAuthenticationSession(
                url: url,
                callback: .customScheme(DigitalOceanOAuth.mobileCallbackScheme)
            ) { [weak self, weak anchor] callback, error in
                Task { @MainActor in
                    guard let self, let anchor, self.webAuthAnchor === anchor else { return }
                    if let error, (error as? ASWebAuthenticationSessionError)?.code != .canceledLogin {
                        self.errorMessage = error.localizedDescription
                    }
                    self.finishWebSession(callback: callback)
                }
            }
            session.presentationContextProvider = anchor
            session.prefersEphemeralWebBrowserSession = ephemeral
            self.webAuthSession = session
            if !session.start() {
                errorMessage = "Could not open the authentication sheet."
                finishWebSession(callback: nil)
            }
        }
    }

    func finishWebSession(callback: URL?) {
        webAuthSession = nil
        webAuthAnchor = nil
        let continuation = webAuthContinuation
        webAuthContinuation = nil
        continuation?.resume(returning: callback)
    }
}

private extension PostDeployOnboardingModel {
    func submitKnownProviderKey(
        providerID: String,
        apiKey: String,
        baseURL: String,
        model: String
    ) async throws {
        var params: [String: AnyCodable] = [
            "provider": AnyCodable(providerID),
            "apiKey": AnyCodable(apiKey)
        ]
        var gqlInput: [String: Any] = ["provider": providerID, "apiKey": apiKey]
        if !baseURL.isEmpty {
            params["baseUrl"] = AnyCodable(baseURL)
            gqlInput["baseUrl"] = baseURL
        }
        if !model.isEmpty {
            params["models"] = AnyCodable([model])
            gqlInput["models"] = [model]
        }
        _ = try await callRPCOrGraphQL(
            rpcMethod: "providers.save_key",
            rpcParams: params,
            graphqlQuery: "mutation SaveKey($input: JSON!) { providers { saveKey(input: $input) { ok } } }",
            graphqlInput: gqlInput
        )
    }

    func submitCustomEndpoint(baseURL: String, apiKey: String, model: String) async throws {
        var params: [String: AnyCodable] = [
            "baseUrl": AnyCodable(baseURL),
            "apiKey": AnyCodable(apiKey)
        ]
        var gqlInput: [String: Any] = ["baseUrl": baseURL, "apiKey": apiKey]
        if !model.isEmpty {
            params["model"] = AnyCodable(model)
            gqlInput["model"] = model
        }
        _ = try await callRPCOrGraphQL(
            rpcMethod: "providers.add_custom",
            rpcParams: params,
            graphqlQuery: "mutation AddCustom($input: JSON!) { providers { addCustom(input: $input) { ok } } }",
            graphqlInput: gqlInput
        )
    }

    func beginOAuthStatusPolling(for serverProviderID: String) {
        oauthPollTask?.cancel()
        oauthPollTask = Task { [weak self] in
            for _ in 0..<90 {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled, let self, self.oauthState != nil else { return }
                if await self.checkOAuthStatusOnce(serverProviderID: serverProviderID) { return }
            }
        }
    }

    @discardableResult
    func checkOAuthStatusOnce(serverProviderID: String) async -> Bool {
        guard let resp = try? await wsClient.send(
            method: "providers.oauth.status",
            params: ["provider": AnyCodable(serverProviderID)]
        ),
              let payload = resp.payload?.value as? [String: Any],
              payload["authenticated"] as? Bool == true else {
            return false
        }
        cancelOAuth()
        configuredProviders.insert(serverProviderID)
        await refreshProviders()
        return true
    }

    @discardableResult
    func callRPCOrGraphQL(
        rpcMethod: String,
        rpcParams: [String: AnyCodable],
        graphqlQuery: String,
        graphqlInput: [String: Any]
    ) async throws -> RPCResponse? {
        if await wsClient.state.isConnected {
            return try await wsClient.send(method: rpcMethod, params: rpcParams)
        }
        try await runGraphQL(query: graphqlQuery, input: graphqlInput)
        return nil
    }

    func runGraphQL(query: String, input: [String: Any]) async throws {
        guard let bearer = server.apiKey, !bearer.isEmpty else {
            throw AuthError.noApiKey
        }
        var request = URLRequest(url: server.graphqlURL)
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: [
            "query": query,
            "variables": ["input": input]
        ])

        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw AuthError.invalidURL
        }
        guard (200..<300).contains(http.statusCode) else {
            let body = String(data: data, encoding: .utf8) ?? "HTTP \(http.statusCode)"
            throw AuthError.serverError(http.statusCode, body)
        }
        if let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let errors = json["errors"] as? [[String: Any]],
           let first = errors.first?["message"] as? String {
            throw AuthError.serverError(http.statusCode, first)
        }
    }
}
