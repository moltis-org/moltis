import SwiftUI

/// Supported cloud LLM providers offered in zero-desktop post-deploy onboarding.
enum CloudProviderOption: String, CaseIterable, Identifiable {
    case anthropic
    case openai
    case openrouter
    case gemini

    var id: String { rawValue }

    var title: String {
        switch self {
        case .anthropic: "Anthropic"
        case .openai: "OpenAI"
        case .openrouter: "OpenRouter"
        case .gemini: "Google Gemini"
        }
    }

    var subtitle: String {
        switch self {
        case .anthropic: "Claude Sonnet & Opus"
        case .openai: "GPT-4o & o3 reasoning"
        case .openrouter: "100+ models with one key"
        case .gemini: "Gemini 2.5 Pro & Flash"
        }
    }

    var placeholder: String {
        switch self {
        case .anthropic: "sk-ant-…"
        case .openai: "sk-…"
        case .openrouter: "sk-or-…"
        case .gemini: "AIza…"
        }
    }

    var tint: Color {
        switch self {
        case .anthropic: MoltisTokens.Brand.accent
        case .openai: MoltisTokens.Status.idle
        case .openrouter: .purple
        case .gemini: MoltisTokens.Brand.digitalOcean
        }
    }
}

/// Zero-desktop onboarding shown right after a fresh DigitalOcean Moltis server
/// pairs: configure an LLM provider key, personalize the assistant name/emoji,
/// and optionally schedule a daily Morning Brief routine.
struct PostDeployOnboardingView: View {
    private static let emojiPresets = ["🤖", "✨", "🦊", "🦉", "⚡️", "🧠", "🛸", "🐙"]

    let server: ServerConnection
    let onComplete: () -> Void

    @EnvironmentObject private var authManager: AuthManager
    @State private var selectedProvider: CloudProviderOption = .anthropic
    @State private var apiKey = ""
    @State private var assistantName = "Moltis"
    @State private var assistantEmoji = "🤖"
    @State private var enableMorningBrief = true
    @State private var isSaving = false
    @State private var errorMessage: String?

    var body: some View {
        Form {
            if let errorMessage {
                Section {
                    BannerCard(
                        symbol: "exclamationmark.triangle.fill",
                        tint: MoltisTokens.Status.blocked,
                        title: "Could Not Save Setup",
                        message: errorMessage
                    )
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
                }
            }

            providerSection
            identitySection
            routineSection
            actionsSection
        }
        .navigationTitle("Set Up Your Assistant")
        .navigationBarTitleDisplayMode(.inline)
    }

    private var providerSection: some View {
        Section {
            ForEach(CloudProviderOption.allCases) { option in
                Button {
                    selectedProvider = option
                } label: {
                    HStack(spacing: MoltisTokens.Space.lg) {
                        SettingsIcon(symbol: "sparkles", color: option.tint)
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                            Text(option.title)
                                .foregroundStyle(.primary)
                            Text(option.subtitle)
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        Spacer(minLength: 0)
                        if selectedProvider == option {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(MoltisTokens.Brand.accent)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }

            SecureField(
                "\(selectedProvider.title) API Key",
                text: $apiKey,
                prompt: Text(verbatim: selectedProvider.placeholder)
            )
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .accessibilityIdentifier("onboarding-provider-key")
        } header: {
            Text("AI Provider")
        } footer: {
            Text("Sent directly over HTTPS to \(server.name) and stored on your server.")
        }
    }

    private var identitySection: some View {
        Section("Assistant Identity") {
            TextField("Assistant Name", text: $assistantName)
                .accessibilityIdentifier("onboarding-assistant-name")

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: MoltisTokens.Space.md) {
                    ForEach(Self.emojiPresets, id: \.self) { emoji in
                        emojiButton(emoji)
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xs)
            }
        }
    }

    private func emojiButton(_ emoji: String) -> some View {
        Button {
            assistantEmoji = emoji
        } label: {
            Text(emoji)
                .font(.title2)
                .frame(width: MoltisTokens.Size.tapTarget, height: MoltisTokens.Size.tapTarget)
                .background(
                    assistantEmoji == emoji
                        ? MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint)
                        : Color.clear,
                    in: Circle()
                )
                .overlay(
                    Circle().strokeBorder(
                        assistantEmoji == emoji ? MoltisTokens.Brand.accent : Color.clear,
                        lineWidth: 1.5
                    )
                )
        }
        .buttonStyle(.plain)
    }

    private var routineSection: some View {
        Section {
            Toggle(isOn: $enableMorningBrief) {
                CloudDeployRow(
                    title: "Morning Brief Routine",
                    detail: "Daily 8:00 AM summary & check-in",
                    symbol: "sun.horizon.fill",
                    color: .orange
                )
            }
        } header: {
            Text("Starter Routine")
        } footer: {
            Text("Creates a scheduled cron job you can edit or pause anytime in Routines.")
        }
    }

    private var actionsSection: some View {
        Section {
            Button {
                Task { await saveAndStart() }
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    if isSaving { ProgressView() }
                    Text(isSaving ? "Configuring Assistant…" : "Save & Start Chatting")
                        .frame(maxWidth: .infinity)
                }
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accent)
            .controlSize(.large)
            .disabled(isSaving)
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets())

            Button("Skip for Now") {
                activateAndFinish()
            }
            .frame(maxWidth: .infinity)
            .foregroundStyle(.secondary)
            .disabled(isSaving)
            .listRowBackground(Color.clear)
        }
    }

    private func saveAndStart() async {
        isSaving = true
        errorMessage = nil
        defer { isSaving = false }

        do {
            guard let bearer = server.apiKey, !bearer.isEmpty else {
                throw AuthError.noApiKey
            }
            try await saveProviderKeyIfNeeded(bearer: bearer)
            try await saveIdentity(bearer: bearer)
            if enableMorningBrief {
                try await saveMorningBriefCron(bearer: bearer)
            }
            activateAndFinish()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func saveProviderKeyIfNeeded(bearer: String) async throws {
        let trimmedKey = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedKey.isEmpty else { return }
        try await runGraphQL(
            bearer: bearer,
            query: "mutation SaveKey($input: JSON!) { providers { saveKey(input: $input) { ok } } }",
            input: ["provider": selectedProvider.rawValue, "apiKey": trimmedKey]
        )
    }

    private func saveIdentity(bearer: String) async throws {
        let trimmedName = assistantName.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalName = trimmedName.isEmpty ? "Moltis" : trimmedName
        try await runGraphQL(
            bearer: bearer,
            query: "mutation UpdateIdentity($input: JSON!) { agents { updateIdentity(input: $input) { ok } } }",
            input: ["name": finalName, "emoji": assistantEmoji]
        )
        authManager.updateServerEmoji(assistantEmoji, for: server.id)
    }

    private func saveMorningBriefCron(bearer: String) async throws {
        let cronInput: [String: Any] = [
            "name": "Morning Brief",
            "enabled": true,
            "sessionTarget": "isolated",
            "schedule": [
                "kind": "cron",
                "expr": "0 8 * * *",
                "tz": TimeZone.current.identifier
            ],
            "payload": [
                "kind": "agentTurn",
                "message": "Prepare a concise Morning Brief summarizing today's priorities and open follow-ups."
            ]
        ]
        try await runGraphQL(
            bearer: bearer,
            query: "mutation AddCron($input: JSON!) { cron { add(input: $input) { ok } } }",
            input: cronInput
        )
    }

    private func activateAndFinish() {
        authManager.switchServer(server)
        onComplete()
    }

    private func runGraphQL(
        bearer: String,
        query: String,
        input: [String: Any]
    ) async throws {
        var request = URLRequest(url: server.graphqlURL)
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")

        let payload: [String: Any] = [
            "query": query,
            "variables": ["input": input]
        ]
        request.httpBody = try JSONSerialization.data(withJSONObject: payload)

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
           let firstMessage = errors.first?["message"] as? String {
            throw AuthError.serverError(http.statusCode, firstMessage)
        }
    }
}
