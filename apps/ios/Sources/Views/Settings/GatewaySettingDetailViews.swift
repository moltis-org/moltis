import SwiftUI

// MARK: - Model Providers

struct ModelProvidersSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var modelStore: ModelStore

    @State private var selectedProvider: CloudProviderOption = .anthropic
    @State private var apiKey = ""

    private var availableProviders: [String] {
        Array(Set(modelStore.models.map(\.provider))).sorted()
    }

    var body: some View {
        Form {
            if !availableProviders.isEmpty {
                Section("Active Providers") {
                    ForEach(availableProviders, id: \.self) { provider in
                        let count = modelStore.models.filter { $0.provider == provider }.count
                        SettingsRowLabel(
                            title: provider,
                            detail: count == 1 ? "1 model" : "\(count) models",
                            symbol: "checkmark.seal.fill",
                            color: MoltisTokens.Status.idle
                        )
                    }
                }
            }

            Section {
                Picker("Provider", selection: $selectedProvider) {
                    ForEach(CloudProviderOption.allCases) { option in
                        Text(option.title).tag(option)
                    }
                }

                SecureField(
                    "\(selectedProvider.title) API Key",
                    text: $apiKey,
                    prompt: Text(verbatim: selectedProvider.placeholder)
                )
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()

                Button {
                    let keyToSave = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
                    Task {
                        let ok = await assistantStore.saveProviderKey(
                            provider: selectedProvider.rawValue,
                            apiKey: keyToSave
                        )
                        if ok {
                            apiKey = ""
                            if !connectionStore.isDemoMode {
                                await modelStore.loadModels()
                            }
                        }
                    }
                } label: {
                    HStack(spacing: MoltisTokens.Space.md) {
                        if assistantStore.actionInFlight.contains("provider-key-\(selectedProvider.rawValue)") {
                            ProgressView().controlSize(.small)
                        }
                        Text("Save API Key")
                    }
                }
                .disabled(
                    !connectionStore.state.isConnected
                        || apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        || assistantStore.actionInFlight.contains("provider-key-\(selectedProvider.rawValue)")
                )
            } header: {
                Text("Add or Rotate API Key")
            } footer: {
                Text(
                    connectionStore.isDemoMode
                        ? "In Demo Mode, API keys are never transmitted or persisted."
                        : "Keys are sent directly to your gateway and never stored on this iPhone."
                )
            }

            SettingsFeedbackSection()
        }
        .navigationTitle("Model Providers")
        .navigationBarTitleDisplayMode(.inline)
    }
}

// MARK: - Memory

struct MemorySettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore

    var body: some View {
        List {
            if let memory = assistantStore.memory {
                Section("Index Status") {
                    LabeledContent("Status", value: memory.enabled ? "Enabled" : "Disabled")
                    LabeledContent("Indexed Files", value: "\(memory.fileCount)")
                    LabeledContent("Chunks", value: "\(memory.chunkCount)")
                    if let backend = memory.backend, !backend.isEmpty {
                        LabeledContent("Backend", value: backend)
                    }
                }
            } else {
                Section {
                    Label(
                        connectionStore.state.isConnected
                            ? "Memory index summary is unavailable on this gateway."
                            : "Connect to your gateway to inspect memory status.",
                        systemImage: "brain.head.profile"
                    )
                    .foregroundStyle(.secondary)
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Memory")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshOverview() }
    }
}

// MARK: - Usage & Cost

struct UsageCostSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore

    var body: some View {
        List {
            if let usage = assistantStore.usage {
                Section("Overview") {
                    if let cost = usage.formattedCost {
                        LabeledContent("Estimated Cost", value: cost)
                            .monospacedDigit()
                    }
                    LabeledContent("Total Tokens", value: usage.formattedTotalTokens)
                        .monospacedDigit()
                    LabeledContent("Input Tokens", value: usage.totalInputTokens.formatted())
                        .monospacedDigit()
                    LabeledContent("Output Tokens", value: usage.totalOutputTokens.formatted())
                        .monospacedDigit()
                    LabeledContent("Sessions", value: "\(usage.sessionCount)")
                        .monospacedDigit()
                }
            } else {
                Section {
                    Label(
                        connectionStore.state.isConnected
                            ? "Usage updates once replies stream from your gateway."
                            : "Connect to your gateway to view usage and cost.",
                        systemImage: "chart.bar.fill"
                    )
                    .foregroundStyle(.secondary)
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Usage & Cost")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshOverview() }
    }
}

// MARK: - Voice

struct VoiceSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore

    var body: some View {
        List {
            Section("Wake Word") {
                Toggle(
                    "Voice Wake",
                    isOn: Binding(
                        get: { assistantStore.voice.voicewakeEnabled },
                        set: { enabled in Task { await assistantStore.setVoicewake(enabled: enabled) } }
                    )
                )
                .disabled(
                    !connectionStore.state.isConnected
                        || assistantStore.actionInFlight.contains("voicewake-set")
                )
            }

            Section("Speech Providers") {
                LabeledContent(
                    "Text-to-Speech",
                    value: assistantStore.voice.ttsEnabled
                        ? (assistantStore.voice.ttsProvider ?? "Enabled")
                        : "On-device fallback"
                )
                LabeledContent(
                    "Speech-to-Text",
                    value: assistantStore.voice.sttEnabled
                        ? (assistantStore.voice.sttProvider ?? "Enabled")
                        : "Apple Speech"
                )
            }

            SettingsFeedbackSection()
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Voice")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshVoiceConfig() }
    }
}

// MARK: - Skills

struct SkillsSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore

    var body: some View {
        List {
            if assistantStore.skills.isEmpty {
                Section {
                    Label("No skills installed on this gateway.", systemImage: "wand.and.stars")
                        .foregroundStyle(.secondary)
                }
            } else {
                Section("\(assistantStore.skills.count) Installed") {
                    ForEach(assistantStore.skills) { skill in
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                            HStack(spacing: MoltisTokens.Space.sm) {
                                Text(skill.name)
                                    .font(.headline)
                                Spacer(minLength: 0)
                                if skill.isProtected {
                                    StatusPill(
                                        text: "Protected",
                                        color: MoltisTokens.Status.unknown,
                                        look: .neutral
                                    )
                                }
                                StatusPill(
                                    text: skill.eligible ? "Ready" : "Unavailable",
                                    color: skill.eligible ? MoltisTokens.Status.idle : MoltisTokens.Status.working,
                                    ink: skill.eligible ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.working,
                                    look: .tinted
                                )
                            }
                            if !skill.description.isEmpty {
                                Text(skill.description)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .padding(.vertical, MoltisTokens.Space.xxs)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Skills")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshSkills() }
    }
}

// MARK: - Shared feedback section

struct SettingsFeedbackSection: View {
    @EnvironmentObject var assistantStore: AssistantStore

    var body: some View {
        if let status = assistantStore.statusMessage {
            Section {
                Label(status, systemImage: "checkmark.circle.fill")
                    .font(.subheadline)
                    .foregroundStyle(MoltisTokens.StatusInk.done)
            }
        }
        if let error = assistantStore.errorMessage {
            Section {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.subheadline)
                    .foregroundStyle(MoltisTokens.StatusInk.blocked)
            }
        }
    }
}
