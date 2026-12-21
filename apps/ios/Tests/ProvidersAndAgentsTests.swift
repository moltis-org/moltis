@testable import Moltis
import XCTest

final class ProvidersAndAgentsTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }

    // MARK: - ManagedAgent / AuthState

    func testDecodesManagedAgentWithInProgressAuth() throws {
        let agent = try decode(ManagedAgent.self, """
        {
          "id": "acp-claude", "name": "Claude Code", "kinds": ["acp-claude"],
          "installed": true, "installable": true, "authenticated": false, "version": "2.1.3",
          "loginHint": "Run claude /login",
          "authMethods": [
            {"id": "claude-ai", "name": "Claude subscription", "description": "Pro or Max", "kind": "oauth"},
            {"id": "key", "name": "API key", "kind": "api_key"},
            {"id": "gh", "name": "Device", "kind": "device_code"}
          ],
          "install": {"state": "succeeded"},
          "auth": {
            "phase": "in_progress", "methodId": "claude-ai", "url": "https://claude.ai/oauth",
            "instructions": "Paste the code", "expectsCode": true, "codeLabel": "Authorization code"
          }
        }
        """)
        XCTAssertEqual(agent.id, "acp-claude")
        XCTAssertEqual(agent.kinds, ["acp-claude"])
        XCTAssertEqual(agent.version, "2.1.3")
        XCTAssertEqual(agent.authMethods.map(\.kind), [.oauth, .apiKey, .deviceCode])
        XCTAssertEqual(agent.install.state, .succeeded)
        XCTAssertEqual(agent.status, .signingIn)
        XCTAssertTrue(agent.hasActiveWork)
        guard case .inProgress(let progress) = agent.auth else {
            return XCTFail("expected in_progress auth")
        }
        XCTAssertEqual(progress.methodId, "claude-ai")
        XCTAssertEqual(progress.url, "https://claude.ai/oauth")
        XCTAssertNil(progress.userCode)
        XCTAssertTrue(progress.expectsCode)
        XCTAssertEqual(progress.codeLabel, "Authorization code")
    }

    func testDecodesFailedSucceededAndUnknownAuthPhases() throws {
        let failed = try decode(ManagedAgentAuthState.self, #"{"phase":"failed","message":"denied"}"#)
        XCTAssertEqual(failed, .failed(message: "denied"))
        let succeeded = try decode(ManagedAgentAuthState.self, #"{"phase":"succeeded"}"#)
        XCTAssertEqual(succeeded, .succeeded)
        let unknown = try decode(ManagedAgentAuthState.self, #"{"phase":"needs_mfa","foo":1}"#)
        XCTAssertEqual(unknown, .unknown("needs_mfa"))
    }

    func testDecodesMinimalAgentAndUnknownKindsLeniently() throws {
        let catalog = try decode(ManagedAgentCatalog.self, """
        {"agents": [
          {"id": "acp-codex", "name": "Codex", "installed": false, "installable": true,
           "authMethods": [{"id": "x", "name": "Passkey", "kind": "passkey"}],
           "install": {"state": "queued", "detail": "waiting"}},
          {"id": "acp-gemini", "name": "Gemini", "installed": false, "installable": true,
           "install": {"state": "failed", "detail": "npm exited 1"}}
        ]}
        """)
        XCTAssertEqual(catalog.agents.count, 2)
        let codex = catalog.agents[0]
        XCTAssertFalse(codex.authenticated)
        XCTAssertNil(codex.auth)
        XCTAssertNil(codex.loginHint)
        XCTAssertEqual(codex.authMethods.first?.kind, .other("passkey"))
        XCTAssertEqual(codex.install.state, .other("queued"))
        XCTAssertEqual(codex.status, .notInstalled)
        XCTAssertEqual(catalog.agents[1].status, .installFailed)
    }

    func testDecodesChangedEventAndRunningInstall() throws {
        let event = try decode(ManagedAgentChangedEvent.self, """
        {"agent": {"id": "acp-gemini", "name": "Gemini CLI", "installed": false, "installable": true,
                   "authenticated": false, "install": {"state": "running", "detail": "npm install"}}}
        """)
        XCTAssertEqual(event.agent.status, .installing)
        XCTAssertTrue(event.agent.hasActiveWork)
    }

    // MARK: - external_agents.list

    func testExternalAgentListDecodingAndKindFromModelId() throws {
        let agents = try decode([ExternalAgentInfo].self, """
        [{"kind": "acp-claude", "name": "ACP: Claude", "installed": true, "isAcp": true, "version": null,
          "models": ["opus"], "efforts": ["high"]},
         {"kind": "claude-code", "name": "Claude Code", "installed": true, "isAcp": false}]
        """)
        XCTAssertEqual(agents.filter(\.isSelectable).map(\.kind), ["acp-claude"])
        XCTAssertEqual(agents[0].models, ["opus"])
        XCTAssertEqual(agents[1].efforts, [])
        XCTAssertEqual(ExternalAgentInfo.kind(fromModelId: "external-agent::acp-claude::opus::high"), "acp-claude")
        XCTAssertEqual(ExternalAgentInfo.kind(fromModelId: "external-agent::acp-gemini"), "acp-gemini")
        XCTAssertNil(ExternalAgentInfo.kind(fromModelId: "anthropic::claude-sonnet-4-6"))
        XCTAssertNil(ExternalAgentInfo.kind(fromModelId: nil))
    }

    // MARK: - providers.available

    func testProviderRowsGroupIntoMembershipsAPIKeysAndLocal() throws {
        let providers = try decode([GatewayProvider].self, """
        [
          {"name": "openai-codex", "displayName": "OpenAI Codex", "authType": "oauth", "configured": false},
          {"name": "github-copilot", "displayName": "GitHub Copilot", "authType": "oauth", "configured": true},
          {"name": "anthropic", "displayName": "Anthropic", "authType": "api-key", "configured": true},
          {"name": "groq", "displayName": "Groq", "authType": "api-key", "configured": false},
          {"name": "custom-together", "displayName": "together.ai", "authType": "api-key",
           "configured": true, "isCustom": true},
          {"name": "ollama", "displayName": "Ollama", "authType": "local", "configured": false,
           "keyOptional": true},
          {"name": "future", "displayName": "Future", "authType": "passkey", "configured": false}
        ]
        """)
        let groups = ProviderGroups(providers)
        XCTAssertEqual(groups.memberships.map(\.name), ["openai-codex", "github-copilot"])
        XCTAssertEqual(groups.memberships.first?.title, "ChatGPT (Codex)")
        XCTAssertEqual(groups.apiKeys.map(\.name), ["anthropic", "groq", "custom-together", "future"])
        XCTAssertEqual(groups.local.map(\.name), ["ollama"])
        XCTAssertEqual(groups.configuredAPIKeys.map(\.name), ["anthropic", "custom-together"])
        XCTAssertEqual(groups.configuredCount, 3)
        XCTAssertEqual(groups.summary, "GitHub Copilot +2")
        // Custom endpoints are not offered in the add picker; search matches title or id.
        XCTAssertEqual(groups.addableAPIKeys(matching: "").map(\.name), ["anthropic", "groq", "future"])
        XCTAssertEqual(groups.addableAPIKeys(matching: "GRO").map(\.name), ["groq"])
        XCTAssertEqual(ProviderGroups([]).summary, nil)
    }

    func testOAuthStartResponseMapsToFlows() throws {
        let device = try decode(ProviderOAuthStartResponse.self, """
        {"deviceFlow": true, "userCode": "ABCD-1234", "verificationUri": "https://github.com/login/device"}
        """)
        XCTAssertEqual(
            device.flow,
            .deviceCode(userCode: "ABCD-1234", verificationURL: URL(string: "https://github.com/login/device"))
        )
        let browser = try decode(ProviderOAuthStartResponse.self, #"{"authUrl": "https://auth.openai.com/x"}"#)
        XCTAssertEqual(browser.flow, .browser(URL(string: "https://auth.openai.com/x")!))
        let done = try decode(ProviderOAuthStartResponse.self, #"{"alreadyAuthenticated": true}"#)
        XCTAssertEqual(done.flow, .alreadyAuthenticated)
        XCTAssertNil(try decode(ProviderOAuthStartResponse.self, "{}").flow)
    }

    func testRPCMessageStripsCodeTag() {
        XCTAssertEqual(AuthError.serverError(0, "[UNKNOWN_METHOD] unknown method: x").rpcMessage, "unknown method: x")
        XCTAssertTrue(AuthError.serverError(0, "[UNKNOWN_METHOD] unknown method: x").isUnknownRPCMethod)
        XCTAssertFalse(AuthError.serverError(0, "[INVALID] nope").isUnknownRPCMethod)
    }

    // MARK: - Demo mode

    @MainActor
    func testDemoSeedsProvidersAgentsAndBindsAgent() async {
        let connection = ConnectionStore()
        connection.startDemo()
        XCTAssertFalse(connection.providerStore.groups.memberships.isEmpty)
        XCTAssertEqual(connection.codingAgentStore.summary, "2 ready")
        let modelStore = connection.modelStore
        guard let agent = modelStore.selectableAgents.first else { return XCTFail("no demo agents") }
        let bound = await modelStore.bindAgent(agent)
        XCTAssertTrue(bound)
        XCTAssertEqual(modelStore.boundAgent?.kind, agent.kind)
        await modelStore.selectModel(id: DemoFixtures.defaultModelId)
        XCTAssertNil(modelStore.boundAgentKind)
    }

    @MainActor
    func testDemoAgentAuthApiKeyFlowCompletes() async {
        let connection = ConnectionStore()
        connection.startDemo()
        let store = connection.codingAgentStore
        guard let gemini = store.agents.first(where: { $0.id == "gemini" }),
              let keyMethod = gemini.authMethods.first(where: { $0.kind == .apiKey }) else {
            return XCTFail("missing demo gemini agent")
        }
        store.openAuth(for: gemini)
        await store.startAuth(agentID: gemini.id, methodID: keyMethod.id)
        XCTAssertEqual(store.currentAuthAgent?.status, .signingIn)
        await store.submitAuth(agentID: gemini.id, code: "  demo-key  ")
        XCTAssertEqual(store.currentAuthAgent?.status, .ready)
        XCTAssertEqual(store.authCompletedName, "Gemini CLI")
    }

    @MainActor
    func testChangedEventUpdatesAgentInPlace() {
        let connection = ConnectionStore()
        connection.startDemo()
        let store = connection.codingAgentStore
        let payload = Data(#"""
        {"agent": {"id": "claude", "name": "Claude Code", "installed": true, "installable": true,
                   "authenticated": true, "install": {"state": "succeeded"}}}
        """#.utf8)
        store.handleChangedEvent(payload)
        XCTAssertEqual(store.agents.first(where: { $0.id == "claude" })?.status, .ready)
        XCTAssertEqual(store.agents.filter { $0.id == "claude" }.count, 1)
        // The event omitted `membership`, so the agent now groups with the others.
        XCTAssertFalse(store.groups.memberships.contains { $0.id == "claude" })
    }

    // MARK: - Memberships

    func testDecodesMembershipWhenPresentAndLenientlyWhenMissing() throws {
        let catalog = try decode(ManagedAgentCatalog.self, """
        {"agents": [
          {"id": "codex", "name": "Codex", "installed": true, "membership": "ChatGPT Plus/Pro"},
          {"id": "gemini", "name": "Gemini CLI", "installed": true, "membership": null},
          {"id": "kimi", "name": "Kimi", "installed": false, "membership": ""},
          {"id": "muse", "name": "Muse", "installed": false, "membership": 3},
          {"id": "opencode", "name": "opencode", "installed": false}
        ]}
        """)
        XCTAssertEqual(catalog.agents.map(\.membership), ["ChatGPT Plus/Pro", nil, nil, nil, nil])
        XCTAssertEqual(catalog.agents.first?.membershipTitle, "ChatGPT")
        XCTAssertTrue(catalog.agents[0].isMembership)
        XCTAssertFalse(catalog.agents[4].isMembership)
    }

    func testMembershipGroupingKeepsCatalogOrder() throws {
        let catalog = try decode(ManagedAgentCatalog.self, """
        {"agents": [
          {"id": "codex", "name": "Codex", "membership": "ChatGPT Plus/Pro"},
          {"id": "claude", "name": "Claude Code", "membership": "Claude Pro/Max"},
          {"id": "antigravity", "name": "Antigravity", "membership": "Google AI Pro/Ultra"},
          {"id": "copilot", "name": "GitHub Copilot CLI", "membership": "Copilot Pro"},
          {"id": "gemini", "name": "Gemini CLI"},
          {"id": "opencode", "name": "opencode"}
        ]}
        """)
        let groups = ManagedAgentGroups(catalog.agents)
        XCTAssertEqual(groups.memberships.map(\.id), ["codex", "claude", "antigravity", "copilot"])
        XCTAssertEqual(
            groups.memberships.map(\.membershipTitle), ["ChatGPT", "Claude", "Antigravity", "GitHub Copilot"]
        )
        XCTAssertEqual(groups.others.map(\.id), ["gemini", "opencode"])
    }

    func testMembershipRowStateFollowsInstallAndAuth() {
        func agent(installed: Bool, installable: Bool = true, authenticated: Bool = false) -> ManagedAgent {
            ManagedAgent(
                id: "x", name: "X", installed: installed, installable: installable,
                authenticated: authenticated, membership: "Plan"
            )
        }
        XCTAssertEqual(MembershipAgentState(agent(installed: true, authenticated: true)), .signedIn)
        XCTAssertEqual(MembershipAgentState(agent(installed: true)), .signIn)
        XCTAssertEqual(MembershipAgentState(agent(installed: false)), .install)
        XCTAssertEqual(MembershipAgentState(agent(installed: false), installing: true), .installing)
        XCTAssertEqual(MembershipAgentState(agent(installed: false, installable: false)), .unavailable)
    }

    @MainActor
    func testDemoMembershipsAndBeginMembershipInstallsFirst() async {
        let connection = ConnectionStore()
        connection.startDemo()
        let store = connection.codingAgentStore
        XCTAssertEqual(store.groups.memberships.map(\.id), ["codex", "claude", "antigravity", "copilot"])
        XCTAssertEqual(
            store.groups.memberships.map { MembershipAgentState($0) }, [.signedIn, .signIn, .unavailable, .signedIn]
        )

        guard let antigravity = store.agents.first(where: { $0.id == "antigravity" }) else {
            return XCTFail("missing demo antigravity")
        }
        await store.beginMembership(antigravity)
        XCTAssertEqual(store.currentAuthAgent?.id, "antigravity")
        XCTAssertFalse(store.startingInstalls.contains("antigravity"))

        guard let opencode = store.agents.first(where: { $0.id == "opencode" }) else {
            return XCTFail("missing demo opencode")
        }
        await store.beginMembership(opencode)
        XCTAssertEqual(store.currentAuthAgent?.status, .installing)
    }
}

// MARK: - Review follow-ups

extension ProvidersAndAgentsTests {
    @MainActor
    func testFailedResignInWithOldCredentialsDoesNotShowSuccess() async {
        let connection = ConnectionStore()
        connection.startDemo()
        let store = connection.codingAgentStore
        guard let codex = store.agents.first(where: { $0.id == "codex" }),
              let method = codex.authMethods.first(where: { $0.kind != .apiKey }) else {
            return XCTFail("missing demo codex sign-in")
        }
        XCTAssertTrue(codex.authenticated)
        store.openAuth(for: codex)
        await store.startAuth(agentID: codex.id, methodID: method.id)
        XCTAssertEqual(store.currentAuthAgent?.status, .signingIn)

        // The new attempt fails while the old credentials are still on disk.
        store.handleChangedEvent(Data(#"""
        {"agent": {"id": "codex", "name": "Codex", "installed": true, "installable": true,
                   "authenticated": true, "membership": "ChatGPT Plus/Pro",
                   "install": {"state": "succeeded"},
                   "auth": {"phase": "failed", "message": "Sign-in was denied."}}}
        """#.utf8))
        XCTAssertNil(store.authCompletedName)
        XCTAssertEqual(store.currentAuthAgent?.auth, .failed(message: "Sign-in was denied."))
    }

    func testSaveKeyParamsIncludeModelOnlyWhenChosen() {
        let withModel = ProviderStore.saveKeyParams(provider: "venice", apiKey: "k", model: "llama-3.3-70b")
        XCTAssertEqual(withModel["model"]?.value as? String, "llama-3.3-70b")
        XCTAssertEqual(withModel["provider"]?.value as? String, "venice")
        let without = ProviderStore.saveKeyParams(provider: "openai", apiKey: "k", model: nil)
        XCTAssertNil(without["model"])
    }

    @MainActor
    func testRequiredModelIsEnforcedBeforeSaving() async {
        let connection = ConnectionStore()
        connection.startDemo()
        let store = connection.providerStore
        let venice = GatewayProvider(
            name: "venice", displayName: "Venice", authType: .apiKey, configured: false, requiresModel: true
        )
        let saved = await store.saveKey(provider: venice, apiKey: "k", model: "  ")
        XCTAssertFalse(saved)
        XCTAssertEqual(store.errorMessage, "Venice needs a model ID.")
    }

    @MainActor
    func testStartResponseConfirmsAnInstantSignInButStaleEventsDoNot() throws {
        let connection = ConnectionStore()
        connection.startDemo()
        let store = connection.codingAgentStore
        guard let codex = store.agents.first(where: { $0.id == "codex" }) else {
            return XCTFail("missing demo codex")
        }
        let succeeded = try JSONDecoder().decode(ManagedAgent.self, from: Data(#"""
        {"id": "codex", "name": "Codex", "installed": true, "installable": true,
         "authenticated": true, "install": {"state": "succeeded"}, "auth": {"phase": "succeeded"}}
        """#.utf8))

        // A `succeeded` left over from an earlier attempt arrives first.
        store.openAuth(for: codex)
        store.beginAuthAttempt()
        store.apply(succeeded)
        XCTAssertNil(store.authCompletedName)

        // The login finished before `auth.start` answered: its response
        // carries only `succeeded`, which completes this attempt.
        store.applyAuthStartResponse(succeeded)
        XCTAssertEqual(store.authCompletedName, "Codex")
    }
}
