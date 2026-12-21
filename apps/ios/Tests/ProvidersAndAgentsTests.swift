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
        XCTAssertEqual(connection.codingAgentStore.summary, "1 ready")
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
        guard let gemini = store.agents.first(where: { $0.id == "acp-gemini" }),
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
        {"agent": {"id": "acp-codex", "name": "Codex", "installed": true, "installable": true,
                   "authenticated": true, "install": {"state": "succeeded"}}}
        """#.utf8)
        store.handleChangedEvent(payload)
        XCTAssertEqual(store.agents.first(where: { $0.id == "acp-codex" })?.status, .ready)
        XCTAssertEqual(store.agents.filter { $0.id == "acp-codex" }.count, 1)
    }
}
