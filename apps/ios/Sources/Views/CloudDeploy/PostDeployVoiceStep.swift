import SwiftUI

/// Step 4: Voice (Optional) — TTS and STT tabs with proper provider icons,
/// covering all Moltis cloud and self-hosted voice providers.
struct PostDeployVoiceStep: View {
    @ObservedObject var model: PostDeployOnboardingModel

    @State private var selectedKind: OnboardingVoiceKind = .tts
    @State private var expandedProviderID: String?
    @State private var showSelfHosted = false
    @State private var apiKey = ""
    @State private var baseURL = ""

    private var providersForKind: [OnboardingVoiceProvider] {
        switch selectedKind {
        case .tts: PostDeployOnboardingCatalog.ttsProviders
        case .stt: PostDeployOnboardingCatalog.sttProviders
        }
    }

    private var cloudProviders: [OnboardingVoiceProvider] {
        providersForKind.filter(\.isCloud)
    }

    private var selfHostedProviders: [OnboardingVoiceProvider] {
        providersForKind.filter { !$0.isCloud }
    }

    var body: some View {
        List {
            Section {
                Picker("Voice Mode", selection: $selectedKind) {
                    ForEach(OnboardingVoiceKind.allCases) { kind in
                        Text(kind.title).tag(kind)
                    }
                }
                .pickerStyle(.segmented)
                .listRowInsets(EdgeInsets(top: 6, leading: 0, bottom: 6, trailing: 0))
                .listRowBackground(Color.clear)
                .onChange(of: selectedKind) { _, _ in
                    expandedProviderID = nil
                    apiKey = ""
                    baseURL = ""
                }
            }

            Section {
                ForEach(cloudProviders) { provider in
                    voiceProviderRow(provider)
                }
            } header: {
                Text(selectedKind == .tts ? "Cloud Text-to-Speech" : "Cloud Speech-to-Text")
            } footer: {
                Text(selectedKind == .tts
                     ? "Let your assistant speak back to you. ElevenLabs shares one key for TTS & Scribe STT; "
                       + "OpenAI reuses your LLM key if configured."
                     : "Transcribe voice messages and talk hands-free. Skip this step anytime and configure "
                       + "later in Settings.")
            }

            if !selfHostedProviders.isEmpty {
                Section {
                    Button {
                        withAnimation(.snappy) { showSelfHosted.toggle() }
                    } label: {
                        HStack(spacing: MoltisTokens.Space.md) {
                            SettingsIcon(symbol: "server.rack", color: .indigo)
                            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                                Text("Self-Hosted & Local Voice")
                                    .foregroundStyle(.primary)
                                Text(selfHostedProviders.map(\.displayName).joined(separator: ", "))
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: showSelfHosted ? "chevron.up" : "chevron.down")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)

                    if showSelfHosted {
                        ForEach(selfHostedProviders) { provider in
                            voiceProviderRow(provider)
                        }
                    }
                } header: {
                    Text("Local / Self-Hosted")
                }
            }
        }
        .listStyle(.insetGrouped)
    }

    private func voiceProviderRow(_ provider: OnboardingVoiceProvider) -> some View {
        let live = model.voiceStatuses[provider.id]
        let isConfigured = live?.available == true
        let isExpanded = expandedProviderID == provider.id

        return VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Button {
                withAnimation(.snappy) {
                    if expandedProviderID == provider.id {
                        expandedProviderID = nil
                    } else {
                        expandedProviderID = provider.id
                        apiKey = ""
                        baseURL = ""
                    }
                }
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    OnboardingBrandIcon(spec: provider.icon)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            Text(provider.displayName)
                                .font(.body.weight(.medium))
                                .foregroundStyle(.primary)
                            if isConfigured {
                                StatusPill(
                                    text: live?.keySource == "llm_provider" ? "From LLM Key" : "Configured",
                                    color: MoltisTokens.Status.done,
                                    look: .tinted
                                )
                            }
                        }
                        Text(provider.description)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                Divider()
                voiceConfigForm(provider)
            }
        }
        .padding(.vertical, MoltisTokens.Space.xxs)
    }

    private func voiceConfigForm(_ provider: OnboardingVoiceProvider) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            if provider.isCloud {
                SecureField(
                    "\(provider.displayName) API Key",
                    text: $apiKey,
                    prompt: Text(verbatim: provider.placeholder)
                )
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            }

            if provider.supportsBaseURL {
                TextField("Base URL (optional, e.g. http://localhost:8000/v1)", text: $baseURL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
            }

            if let keyURL = provider.keyURL, let url = URL(string: keyURL) {
                Link(destination: url) {
                    Label("Get API key at \(provider.keyURLLabel ?? keyURL)", systemImage: "arrow.up.right.square")
                        .font(.footnote)
                }
            }

            if let hint = provider.hint {
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(MoltisTokens.Brand.accent)
            }

            voiceSaveButton(provider)
        }
    }

    private func voiceSaveButton(_ provider: OnboardingVoiceProvider) -> some View {
        let missingCloudCreds = provider.isCloud
            && apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && baseURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return Button {
            Task {
                let ok = await model.saveVoiceProvider(
                    provider: provider,
                    apiKey: apiKey,
                    baseURL: baseURL
                )
                if ok {
                    apiKey = ""
                    baseURL = ""
                    expandedProviderID = nil
                }
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                if model.isBusy { ProgressView() }
                Text(model.isBusy ? "Saving…" : (provider.isCloud ? "Save & Enable" : "Enable Provider"))
            }
            .frame(maxWidth: .infinity)
        }
        .moltisButtonKind(.prominent)
        .tint(MoltisTokens.Brand.accent)
        .disabled(model.isBusy || missingCloudCreds)
    }
}
