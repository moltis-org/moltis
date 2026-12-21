@testable import Moltis
import SwiftUI
import XCTest

final class PostDeployOnboardingTests: XCTestCase {
    @MainActor
    func testInterruptedSetupShowsRecoveryAndPreservesServerErrors() throws {
        let server = ServerConnection(name: "starter", url: try XCTUnwrap(URL(string: "https://example.com")))
        let model = PostDeployOnboardingModel(server: server, initialStep: .identity)
        model.userName = "Alex"
        model.reportStepError(CancellationError())
        XCTAssertTrue(try XCTUnwrap(model.errorMessage).contains("Save & Continue"))
        XCTAssertEqual(model.userName, "Alex")
        XCTAssertEqual(model.step, .identity)

        model.goNext()
        model.reportStepError(URLError(.cancelled))
        XCTAssertTrue(try XCTUnwrap(model.errorMessage).contains("Check your connection"))
        model.reportStepError(AuthError.invalidCredentials)
        XCTAssertEqual(model.errorMessage, AuthError.invalidCredentials.localizedDescription)
    }

    @MainActor
    func testIdentitySaveKeepsInputAndAllowsRetryWithoutAPairedKey() async throws {
        let server = ServerConnection(name: "starter", url: try XCTUnwrap(URL(string: "https://example.com")))
        let model = PostDeployOnboardingModel(server: server, initialStep: .identity)
        model.authStatus.hasPasskey = true
        model.userName = " Alex "
        model.assistantName = " Finch "
        model.assistantTheme = " concise "
        model.userTimezone = "America/Los_Angeles"
        let input = model.identityPayload()
        XCTAssertEqual(input, [
            "name": "Finch", "emoji": model.assistantEmoji, "theme": "concise",
            "user_name": "Alex", "user_timezone": "America/Los_Angeles"
        ])

        let manager = AuthManager()
        await model.saveIdentityAndContinue(authManager: manager)
        XCTAssertFalse(model.isBusy)
        XCTAssertFalse(model.identitySaved)
        XCTAssertEqual(model.step, .identity)
        XCTAssertEqual(model.errorMessage, AuthError.noApiKey.localizedDescription)
        XCTAssertEqual(model.identityPayload(), input)

        model.jumpTo(.summary)
        model.enableMorningBrief = false
        let finished = await model.finishOnboarding(authManager: manager)
        XCTAssertFalse(finished)
        XCTAssertNil(manager.activeServer)
        XCTAssertFalse(model.isBusy)
    }

    @MainActor
    func testOnboardingActionBarStaysCompactWhileSaving() {
        for width: CGFloat in [320, 393] {
            for step in PostDeployOnboardingStep.allCases {
                func height(isBusy: Bool) -> CGFloat {
                    let bar = OnboardingActionBar(step: step, isBusy: isBusy, onBack: {}, onPrimary: {})
                    let host = UIHostingController(rootView: bar.dynamicTypeSize(.large))
                    return host.sizeThatFits(in: CGSize(width: width, height: 200)).height
                }
                let idle = height(isBusy: false)
                let controls = idle - 2 * MoltisTokens.Space.xs
                XCTAssertGreaterThanOrEqual(controls, 44, "\(step) at \(width)")
                XCTAssertLessThanOrEqual(controls, 48, "\(step) at \(width)")
                XCTAssertEqual(height(isBusy: true), idle, accuracy: 0.5, "\(step) at \(width)")
            }
        }
    }

    @MainActor
    func testLeavingSetupCancelsPendingPasskeyBeforePresentation() async throws {
        let url = try XCTUnwrap(URL(string: "https://box.example.com"))
        let model = PostDeployOnboardingModel(server: ServerConnection(name: "starter", url: url))
        model.addPasskey(password: "temporary")
        let registration = try XCTUnwrap(model.passkeyTask)
        XCTAssertTrue(model.isBusy)
        model.cleanup()
        XCTAssertTrue(registration.isCancelled)
        await registration.value
        XCTAssertNil(model.passkeyTask)
        XCTAssertNil(model.webAuthSession)
        XCTAssertNil(model.errorMessage)
        XCTAssertFalse(model.isBusy)
        XCTAssertFalse(model.authStatus.hasPasskey)
    }

    func testPasskeySheetKeepsAdminSessionAndChallengeIDInApp() throws {
        let server = try XCTUnwrap(URL(string: "https://box.example.com"))
        let registration = try PostDeployPasskey(server: server, challenge: [
            "challenge_id": "native-only",
            "options": ["publicKey": ["rp": ["id": "box.example.com"], "challenge": "a-b_c"]],
            "password": "never-forward"
        ])
        XCTAssertEqual(registration.url.path, "/ios-passkey.html")
        XCTAssertNil(registration.url.query)
        XCTAssertFalse(registration.url.absoluteString.contains("native-only"))
        XCTAssertFalse(registration.url.absoluteString.contains("never-forward"))
        let fragment = try XCTUnwrap(URLComponents(url: registration.url, resolvingAgainstBaseURL: false)?.fragment)
        let request = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(fragment.utf8)) as? [String: Any])
        let state = try XCTUnwrap(request["state"] as? String)
        var callback = try XCTUnwrap(URLComponents(string: "moltis://passkey/\(state)"))
        callback.fragment = """
        {"type":"public-key","id":"abc","rawId":"abc","response":{"clientDataJSON":"AQ","attestationObject":"Ag"}}
        """
        let body = try registration.finishBody(callback: XCTUnwrap(callback.url))
        XCTAssertEqual(body["challenge_id"] as? String, "native-only")
        callback.path = "/wrong"
        XCTAssertThrowsError(try registration.finishBody(callback: XCTUnwrap(callback.url)))
        callback.path = "/\(state)"
        callback.host = "oauth"
        XCTAssertThrowsError(try registration.finishBody(callback: XCTUnwrap(callback.url)))
        callback.host = "passkey"
        callback.fragment = "{}"
        XCTAssertThrowsError(try registration.finishBody(callback: XCTUnwrap(callback.url)))
    }

    func testPasskeyRegistrationRequiresThePairedHTTPSOrigin() throws {
        for url in ["http://box.example.com", "https://user@box.example.com", "https://box.example.com/?x"] {
            XCTAssertThrowsError(try PostDeployPasskey.pageURL(for: XCTUnwrap(URL(string: url))))
        }
        let server = try XCTUnwrap(URL(string: "https://box.example.com"))
        XCTAssertThrowsError(try PostDeployPasskey(server: server, challenge: [
            "challenge_id": "challenge",
            "options": ["publicKey": ["rp": ["id": "other.example.com"]]]
        ]))
    }

    @MainActor
    func testPairingOpensOnboardingAndBackKeepsThePairedServer() throws {
        let deploy = CloudDeployModel()
        let server = ServerConnection(name: "starter", url: try XCTUnwrap(URL(string: "https://example.com")))
        XCTAssertNil(deploy.onboardingServer)

        deploy.completedServer = server
        XCTAssertEqual(deploy.onboardingServer, server)

        // SwiftUI clears the destination binding on Back.
        deploy.onboardingServer = nil
        XCTAssertEqual(deploy.completedServer, server)
        XCTAssertNil(deploy.onboardingServer)

        deploy.onboardingServer = deploy.completedServer
        XCTAssertEqual(deploy.onboardingServer, server)
        deploy.startAnother()
        XCTAssertNil(deploy.completedServer)
        XCTAssertNil(deploy.onboardingServer)
    }

    // MARK: - Step Progression & Variant D Progress Math

    func testStepProgressionAndVariantDLabels() {
        XCTAssertEqual(PostDeployOnboardingStep.totalCount, 6)
        XCTAssertEqual(PostDeployOnboardingStep.security.progressFraction, 1.0 / 6.0, accuracy: 0.0001)
        XCTAssertEqual(PostDeployOnboardingStep.summary.progressFraction, 1.0, accuracy: 0.0001)

        XCTAssertEqual(PostDeployOnboardingStep.security.nextStep, .identity)
        XCTAssertNil(PostDeployOnboardingStep.security.previousStep)
        XCTAssertEqual(PostDeployOnboardingStep.security.nextLabel, "Next: Identity")

        XCTAssertEqual(PostDeployOnboardingStep.identity.nextStep, .models)
        XCTAssertEqual(PostDeployOnboardingStep.models.nextStep, .voice)
        XCTAssertEqual(PostDeployOnboardingStep.voice.nextStep, .channels)
        XCTAssertEqual(PostDeployOnboardingStep.channels.nextStep, .summary)
        XCTAssertNil(PostDeployOnboardingStep.summary.nextStep)
        XCTAssertEqual(PostDeployOnboardingStep.summary.nextLabel, "Final step")

        XCTAssertTrue(PostDeployOnboardingStep.voice.isSkippable)
        XCTAssertTrue(PostDeployOnboardingStep.channels.isSkippable)
        XCTAssertFalse(PostDeployOnboardingStep.security.isSkippable)
        XCTAssertFalse(PostDeployOnboardingStep.summary.isSkippable)
    }

    // MARK: - Provider, ACP, Voice & Channel Catalog Coverage

    func testLLMCatalogCoversMembershipsPopularMoreAndACP() {
        let membershipIDs = Set(PostDeployOnboardingCatalog.membershipProviders.map(\.id))
        XCTAssertTrue(membershipIDs.contains("github-copilot"))
        XCTAssertTrue(membershipIDs.contains("github-copilot-enterprise"))
        XCTAssertTrue(membershipIDs.contains("openai-codex"))
        XCTAssertTrue(membershipIDs.contains("kimi-code-oauth"))

        let popularIDs = Set(PostDeployOnboardingCatalog.popularAPIKeyProviders.map(\.id))
        XCTAssertEqual(popularIDs, ["anthropic", "openai", "gemini", "openrouter"])

        let moreIDs = Set(PostDeployOnboardingCatalog.moreAPIKeyProviders.map(\.id))
        for expected in [
            "groq", "xai", "deepseek", "mistral", "fireworks", "cerebras",
            "minimax", "moonshot", "zai", "zai-code", "kimi-code", "venice", "nearai", "opencode-zen"
        ] {
            XCTAssertTrue(moreIDs.contains(expected), "Missing provider \(expected) in More Providers")
        }

        // Every provider has a non-empty icon asset name
        for provider in PostDeployOnboardingCatalog.allLLMProviders {
            XCTAssertNotNil(provider.icon.assetName, "Provider \(provider.id) should have a brand icon asset")
        }

        // ACP agents list includes Claude Code, Codex CLI, Gemini CLI, OpenCode
        let acpIDs = Set(PostDeployOnboardingCatalog.defaultACPAgents.map(\.id))
        XCTAssertEqual(acpIDs, ["claude", "codex", "gemini", "opencode"])
    }

    func testVoiceCatalogCoversAllSupportedTTSAndSTTProviders() {
        let ttsIDs = Set(PostDeployOnboardingCatalog.ttsProviders.map(\.id))
        XCTAssertEqual(ttsIDs, ["elevenlabs", "openai-tts", "google-tts", "piper", "coqui"])

        let sttIDs = Set(PostDeployOnboardingCatalog.sttProviders.map(\.id))
        XCTAssertEqual(
            sttIDs,
            [
                "whisper", "elevenlabs-stt", "groq", "deepgram", "google",
                "mistral", "whisper-local", "whisper-cli", "sherpa-onnx", "voxtral-local"
            ]
        )

        // Cloud voice providers all have brand icons and API key URLs
        let allCloudVoice = (PostDeployOnboardingCatalog.ttsProviders + PostDeployOnboardingCatalog.sttProviders)
            .filter(\.isCloud)
        for provider in allCloudVoice {
            XCTAssertNotNil(provider.icon.assetName, "Cloud voice provider \(provider.id) missing brand icon")
            XCTAssertNotNil(provider.keyURL, "Cloud voice provider \(provider.id) missing keyURL")
        }
    }

    func testChannelCatalogCoversAllEightChannelsWithSetupGuides() {
        XCTAssertEqual(OnboardingChannelType.allCases.count, 8)
        for channel in OnboardingChannelType.allCases {
            XCTAssertNotNil(channel.icon.assetName, "Channel \(channel.rawValue) missing brand icon")
            XCTAssertFalse(channel.setupSteps.isEmpty, "Channel \(channel.rawValue) missing setup guide steps")
        }
        XCTAssertEqual(OnboardingChannelType.telegram.portalURL, "https://t.me/BotFather")
        XCTAssertEqual(OnboardingChannelType.discord.portalURL, "https://discord.com/developers/applications")
        XCTAssertEqual(OnboardingChannelType.slack.portalURL, "https://api.slack.com/apps")
    }

    func testDiscordInviteURLDecodedFromBotToken() {
        // Base64("123456789012345678") = "MTIzNDU2Nzg5MDEyMzQ1Njc4"
        let token = "MTIzNDU2Nzg5MDEyMzQ1Njc4.GhIjKl.signature_part_here"
        let invite = PostDeployOnboardingCatalog.discordInviteURL(from: token)
        XCTAssertEqual(
            invite,
            "https://discord.com/oauth2/authorize?client_id=123456789012345678&scope=bot&permissions=100352"
        )
        XCTAssertNil(PostDeployOnboardingCatalog.discordInviteURL(from: "not-a-discord-token"))
        XCTAssertNil(PostDeployOnboardingCatalog.discordInviteURL(from: ""))
    }

    // MARK: - Default iPhone Timezone & Security Summary

    @MainActor
    func testModelDefaultsToPhoneTimezoneAndClearsBootstrapPassword() throws {
        let serverURL = try XCTUnwrap(URL(string: "https://203-0-113-10.sslip.io"))
        let server = ServerConnection(name: "moltis-nyc3-test", url: serverURL)
        let model = PostDeployOnboardingModel(server: server, bootstrapPassword: "ephemeral-random-password")

        XCTAssertEqual(model.step, .security)
        XCTAssertEqual(model.userTimezone, TimeZone.current.identifier)
        XCTAssertTrue(model.isUsingPhoneTimezone)
        XCTAssertEqual(model.bootstrapPassword, "ephemeral-random-password")
        XCTAssertEqual(model.securitySummary, "Random server password + Keychain API key")

        model.goNext()
        XCTAssertEqual(model.step, .identity)
        model.goBack()
        XCTAssertEqual(model.step, .security)

        model.cleanup()
        XCTAssertNil(model.bootstrapPassword)
    }

    func testBootstrapInfoDecodesWithAndWithoutAdminPassword() throws {
        let legacyJSON = Data("""
        {"server_name":"box","server_url":"https://1-2-3-4.sslip.io","api_key":"mk_test"}
        """.utf8)
        let legacy = try JSONDecoder().decode(MoltisBootstrapInfo.self, from: legacyJSON)
        XCTAssertEqual(legacy.serverName, "box")
        XCTAssertNil(legacy.adminPassword)

        let fullJSON = Data("""
        {"server_name":"box","server_url":"https://1-2-3-4.sslip.io","api_key":"mk_test","admin_password":"pw123"}
        """.utf8)
        let full = try JSONDecoder().decode(MoltisBootstrapInfo.self, from: fullJSON)
        XCTAssertEqual(full.adminPassword, "pw123")
    }
}
