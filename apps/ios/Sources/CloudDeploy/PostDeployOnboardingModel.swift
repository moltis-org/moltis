import AuthenticationServices
import Foundation
import UIKit

/// Ephemeral OAuth state while signing into a membership provider (e.g. GitHub Copilot or OpenAI Codex).
struct OnboardingOAuthState: Equatable {
    let providerID: String
    let serverProviderID: String
    let isDeviceFlow: Bool
    let userCode: String?
    let verificationURI: String?
    let verificationURIComplete: String?
    let authURL: String?
}

/// Live voice provider status merged from `voice.providers.all`.
struct OnboardingVoiceLiveStatus: Equatable {
    var available: Bool
    var enabled: Bool
    var keySource: String?
}

/// Connected channel summary tracked during onboarding.
struct OnboardingConnectedChannel: Identifiable, Equatable {
    let id: String
    let type: OnboardingChannelType
    let accountID: String
}

/// Live server auth summary from `GET /api/auth/status`.
struct OnboardingAuthStatus: Equatable {
    var hasPassword = true
    var hasPasskey = false
    var webauthnAvailable = true
    var passkeyOrigins: [String] = []
}

/// Coordinates the 6-step native iOS post-deploy onboarding wizard over
/// `MoltisWSClient` RPC + ephemeral HTTPS auth calls.
@MainActor
final class PostDeployOnboardingModel: ObservableObject {
    let server: ServerConnection
    /// Memory-only random password generated during cloud-init; never persisted to disk.
    @Published var bootstrapPassword: String?
    @Published var step: PostDeployOnboardingStep = .security
    @Published var isLoadingServerData = false
    @Published var isBusy = false
    @Published var errorMessage: String?

    // Step 1: Security
    @Published var authStatus = OnboardingAuthStatus()
    @Published var customPasswordSaved = false
    @Published var vaultRecoveryKey: String?

    // Step 2: Identity & Timezone
    @Published var userName = ""
    @Published var userTimezone: String = TimeZone.current.identifier
    @Published var assistantName = "Moltis"
    @Published var assistantEmoji = "🤖"
    @Published var assistantTheme = ""
    @Published var identitySaved = false

    // Step 3: Language Models
    @Published var configuredProviders: Set<String> = []
    @Published var customProviderNames: [String] = []
    @Published var acpAgents: [OnboardingACPAgent] = PostDeployOnboardingCatalog.defaultACPAgents
    @Published var oauthState: OnboardingOAuthState?

    // Step 4: Voice
    @Published var voiceStatuses: [String: OnboardingVoiceLiveStatus] = [:]

    // Step 5: Channels
    @Published var connectedChannels: [OnboardingConnectedChannel] = []

    // Step 6: Ready & Routine
    @Published var enableMorningBrief = true

    let wsClient = MoltisWSClient()
    var oauthPollTask: Task<Void, Never>?
    var passkeyTask: Task<Void, Never>?
    var webAuthAnchor: OnboardingWebAuthAnchor?
    var webAuthSession: ASWebAuthenticationSession?
    var webAuthContinuation: CheckedContinuation<URL?, Never>?

    init(
        server: ServerConnection,
        bootstrapPassword: String? = nil,
        initialStep: PostDeployOnboardingStep = .security
    ) {
        self.server = server
        self.bootstrapPassword = bootstrapPassword
        self.step = initialStep
    }

    var serverHost: String {
        server.baseURL.host ?? server.baseURL.absoluteString
    }

    var detectedTimezoneID: String {
        TimeZone.current.identifier
    }

    var isUsingPhoneTimezone: Bool {
        userTimezone == detectedTimezoneID
    }

    var configuredModelDisplayNames: [String] {
        let known = PostDeployOnboardingCatalog.allLLMProviders
            .filter { configuredProviders.contains($0.serverProviderID) || configuredProviders.contains($0.id) }
            .map(\.displayName)
        var seen = Set<String>()
        return (known + customProviderNames).filter { seen.insert($0).inserted }
    }

    var installedACPAgents: [OnboardingACPAgent] {
        acpAgents.filter(\.installed)
    }

    var configuredTTSNames: [String] {
        PostDeployOnboardingCatalog.ttsProviders
            .filter { voiceStatuses[$0.id]?.available == true }
            .map(\.displayName)
    }

    var configuredSTTNames: [String] {
        PostDeployOnboardingCatalog.sttProviders
            .filter { voiceStatuses[$0.id]?.available == true }
            .map(\.displayName)
    }

    var securitySummary: String {
        if authStatus.hasPasskey {
            return "Passkey + HTTPS active"
        }
        if customPasswordSaved {
            return "Custom password + HTTPS"
        }
        return "Random server password + Keychain API key"
    }

    var identitySummary: String {
        let trimmedUser = userName.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedAgent = assistantName.trimmingCharacters(in: .whitespacesAndNewlines)
        let agentPart = "\(assistantEmoji) \(trimmedAgent.isEmpty ? "Moltis" : trimmedAgent)"
        if trimmedUser.isEmpty {
            return "\(agentPart) · \(userTimezone)"
        }
        return "\(trimmedUser) & \(agentPart) · \(userTimezone)"
    }

    var voiceSummary: String {
        let all = configuredTTSNames + configuredSTTNames
        if all.isEmpty { return "Skipped — add anytime in Settings" }
        return all.prefix(3).joined(separator: ", ")
    }

    var channelsSummary: String {
        if connectedChannels.isEmpty { return "Skipped — connect anytime in Settings" }
        return connectedChannels.map { "\($0.type.displayName) (\($0.accountID))" }.joined(separator: ", ")
    }

    func formattedTimezoneLabel(_ identifier: String) -> String {
        guard let tz = TimeZone(identifier: identifier) else { return identifier }
        let seconds = tz.secondsFromGMT()
        let hours = seconds / 3600
        let minutes = abs(seconds % 3600) / 60
        let sign = hours >= 0 ? "+" : ""
        let offset = minutes == 0
            ? "GMT\(sign)\(hours)"
            : String(format: "GMT%@%d:%02d", sign, hours, minutes)
        return "\(identifier) (\(offset))"
    }

    // MARK: - Lifecycle

    func start() async {
        isLoadingServerData = true
        defer { isLoadingServerData = false }

        async let authCheck: Void = refreshAuthStatus()
        do {
            _ = try await wsClient.connect(to: server, autoReconnect: true)
            await refreshAllCatalogStates()
        } catch {
            // Live RPC enrichment is best-effort; steps remain usable with static catalogs & GraphQL fallback.
        }
        await authCheck
    }

    func cleanup() {
        oauthPollTask?.cancel()
        oauthPollTask = nil
        passkeyTask?.cancel()
        webAuthSession?.cancel()
        finishWebSession(callback: nil)
        bootstrapPassword = nil
        let client = wsClient
        Task { await client.disconnect() }
    }

    func reportStepError(_ error: Error) {
        guard CloudDeployModel.isCancellationError(error) else {
            errorMessage = error.localizedDescription
            return
        }
        // A lost socket cancels pending requests even when the user didn't cancel.
        errorMessage = step == .identity
            ? "The save was interrupted. Your entries are still here. Tap Save & Continue to try again."
            : "Setup was interrupted. Check your connection and review this step before trying again."
    }

    // MARK: - Navigation

    func goNext() {
        errorMessage = nil
        if let next = step.nextStep {
            step = next
        }
    }

    func goBack() {
        errorMessage = nil
        if let prev = step.previousStep {
            step = prev
        }
    }

    func jumpTo(_ target: PostDeployOnboardingStep) {
        errorMessage = nil
        step = target
    }

    // MARK: - Secure Clipboard Helper

    func copySensitiveToClipboard(_ value: String) {
        UIPasteboard.general.setItems(
            [[UIPasteboard.typeAutomatic: value]],
            options: [
                .localOnly: true,
                .expirationDate: Date().addingTimeInterval(60)
            ]
        )
    }
}

// MARK: - Live Server Refresh

extension PostDeployOnboardingModel {
    func refreshAuthStatus() async {
        let url = server.baseURL.appendingPathComponent("api/auth/status")
        var request = URLRequest(url: url)
        request.timeoutInterval = 10
        guard let (data, response) = try? await URLSession.shared.data(for: request),
              let http = response as? HTTPURLResponse,
              (200..<300).contains(http.statusCode),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return
        }
        authStatus = OnboardingAuthStatus(
            hasPassword: json["has_password"] as? Bool ?? true,
            hasPasskey: (json["has_passkeys"] as? Bool ?? false)
                || (json["has_passkey"] as? Bool ?? false)
                || ((json["passkey_count"] as? Int ?? 0) > 0),
            webauthnAvailable: json["webauthn_available"] as? Bool ?? true,
            passkeyOrigins: json["passkey_origins"] as? [String] ?? []
        )
    }

    func refreshAllCatalogStates() async {
        await refreshProviders()
        await refreshACPAgents()
        await refreshVoiceProviders()
        await refreshChannels()
    }

    func refreshProviders() async {
        guard let resp = try? await wsClient.send(method: "providers.available"),
              let rows = resp.payload?.value as? [[String: Any]] else {
            return
        }
        var configured = Set<String>()
        var customNames: [String] = []
        let knownIDs = Set(PostDeployOnboardingCatalog.allLLMProviders.map(\.serverProviderID))
        for row in rows {
            guard let name = row["name"] as? String else { continue }
            if row["configured"] as? Bool == true {
                configured.insert(name)
                if !knownIDs.contains(name) {
                    let display = row["displayName"] as? String ?? name
                    customNames.append(display)
                }
            }
        }
        configuredProviders = configured
        customProviderNames = customNames
    }

    func refreshACPAgents() async {
        guard let resp = try? await wsClient.send(method: "external_agents.list"),
              let rows = resp.payload?.value as? [[String: Any]] else {
            return
        }
        let detected: [OnboardingACPAgent] = rows.compactMap { row in
            guard row["isAcp"] as? Bool == true,
                  let kind = row["kind"] as? String else {
                return nil
            }
            let name = row["name"] as? String ?? kind
            let installed = row["installed"] as? Bool ?? false
            return OnboardingACPAgent(
                id: kind,
                name: name,
                subtitle: installed ? "Detected on server · ready in chat" : "ACP coding agent",
                icon: PostDeployOnboardingCatalog.iconForACPAgent(kind: kind),
                installed: installed
            )
        }
        if !detected.isEmpty {
            acpAgents = detected
        }
    }

    func refreshVoiceProviders() async {
        guard let resp = try? await wsClient.send(method: "voice.providers.all"),
              let root = resp.payload?.value as? [String: Any] else {
            return
        }
        var updated: [String: OnboardingVoiceLiveStatus] = [:]
        for sectionKey in ["tts", "stt"] {
            guard let list = root[sectionKey] as? [[String: Any]] else { continue }
            for row in list {
                guard let id = row["id"] as? String else { continue }
                updated[id] = OnboardingVoiceLiveStatus(
                    available: row["available"] as? Bool ?? false,
                    enabled: row["enabled"] as? Bool ?? false,
                    keySource: row["keySource"] as? String
                )
            }
        }
        voiceStatuses = updated
    }

    func refreshChannels() async {
        guard let resp = try? await wsClient.send(method: "channels.status"),
              let root = resp.payload?.value as? [String: Any],
              let list = root["channels"] as? [[String: Any]] else {
            return
        }
        let mapped: [OnboardingConnectedChannel] = list.compactMap { row in
            guard let rawType = row["type"] as? String,
                  let channelType = OnboardingChannelType(rawValue: rawType) else {
                return nil
            }
            let account = row["account_id"] as? String ?? row["accountId"] as? String ?? "default"
            return OnboardingConnectedChannel(id: "\(rawType):\(account)", type: channelType, accountID: account)
        }
        if !mapped.isEmpty {
            connectedChannels = mapped
        }
    }
}

/// Presentation anchor for `ASWebAuthenticationSession` during passkey & OAuth flows.
@MainActor
final class OnboardingWebAuthAnchor: NSObject, ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        if let active = scenes.first(where: { $0.activationState == .foregroundActive }),
           let keyWindow = active.windows.first(where: \.isKeyWindow) ?? active.windows.first {
            return keyWindow
        }
        return scenes.first?.windows.first ?? ASPresentationAnchor()
    }
}
