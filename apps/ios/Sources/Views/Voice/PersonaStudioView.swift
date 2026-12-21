import SwiftUI

private struct PersonaThemeOption: Identifiable {
    let id: String
    let label: String
    let color: Color

    static let all: [PersonaThemeOption] = [
        PersonaThemeOption(id: "coral", label: "Coral", color: MoltisTokens.Brand.accent),
        PersonaThemeOption(id: "emerald", label: "Emerald", color: MoltisTokens.spacePalette[0]),
        PersonaThemeOption(id: "amber", label: "Amber", color: MoltisTokens.spacePalette[1]),
        PersonaThemeOption(id: "cobalt", label: "Cobalt", color: MoltisTokens.spacePalette[2]),
        PersonaThemeOption(id: "violet", label: "Violet", color: MoltisTokens.spacePalette[3]),
        PersonaThemeOption(id: "teal", label: "Teal", color: MoltisTokens.spacePalette[5])
    ]
}

private struct PersonaSoulTemplate: Identifiable {
    var id: String { title }
    let title: String
    let body: String

    static let all: [PersonaSoulTemplate] = [
        PersonaSoulTemplate(
            title: "Chief of Staff",
            body: "Be proactive, concise, and warm. Surface priorities clearly, draft ready-to-send replies, "
                + "and protect my focus time."
        ),
        PersonaSoulTemplate(
            title: "Staff Engineer",
            body: "Be direct, technically rigorous, and pragmatic. Prefer concrete trade-offs, minimal diffs, "
                + "and verified facts over speculation."
        ),
        PersonaSoulTemplate(
            title: "Calm Partner",
            body: "Communicate with clarity and calm momentum. Keep lists scannable and suggest one helpful next step."
        )
    ]
}

struct PersonaStudioView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore

    @State var name = ""
    @State var emoji = "🤖"
    @State var selectedTheme = "coral"
    @State var soulText = ""
    @State private var initialized = false

    let emojiChoices = ["🤖", "✨", "🦊", "🦉", "⚡️", "🌊", "🌿", "🧠", "🛰️", "🔥"]

    var activeThemeColor: Color {
        PersonaThemeOption.all.first(where: { $0.id == selectedTheme })?.color ?? MoltisTokens.Brand.accent
    }

    var body: some View {
        Form {
            previewSection
            identitySection
            voiceSection
            soulSection
            feedbackSection
        }
        .navigationTitle("Persona & Soul")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            if !initialized {
                loadFromStore()
                initialized = true
            }
            if connectionStore.state.isConnected {
                await assistantStore.refreshOverview()
                await assistantStore.refreshVoiceConfig()
                await assistantStore.refreshSoul()
                loadFromStore()
            }
        }
    }

    private func loadFromStore() {
        name = assistantStore.identity.name
        emoji = assistantStore.identity.emoji
        if let theme = assistantStore.identity.theme,
           PersonaThemeOption.all.contains(where: { $0.id == theme }) {
            selectedTheme = theme
        }
        if assistantStore.soulLoaded {
            soulText = assistantStore.soulText
        }
    }
}

private extension PersonaStudioView {
    var previewSection: some View {
        Section {
            HStack(spacing: MoltisTokens.Space.lg) {
                Text(emoji.isEmpty ? "🤖" : emoji)
                    .font(.system(size: 38))
                    .frame(width: 64, height: 64)
                    .background(activeThemeColor.opacity(MoltisTokens.Opacity.tint), in: Circle())
                    .overlay { Circle().stroke(activeThemeColor.opacity(0.4), lineWidth: 1.5) }

                VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                    Text(name.isEmpty ? "Moltis" : name).font(.title3.weight(.bold))
                    Text("Identity & SOUL.md sync directly to your gateway.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.vertical, MoltisTokens.Space.xs)
        }
    }

    var identitySection: some View {
        Section("Identity") {
            TextField("Assistant Name", text: $name)
            emojiPickerRow
            themePickerRow

            Button {
                Task {
                    await assistantStore.updateIdentity(name: name, emoji: emoji, theme: selectedTheme)
                }
            } label: {
                HStack {
                    if assistantStore.actionInFlight.contains("identity-save") {
                        ProgressView().controlSize(.small)
                    }
                    Text("Save Identity").font(.subheadline.weight(.semibold))
                }
            }
            .disabled(
                !connectionStore.state.isConnected
                    || name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    || assistantStore.actionInFlight.contains("identity-save")
            )
        }
    }

    var emojiPickerRow: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            Text("Avatar Emoji").font(.caption).foregroundStyle(.secondary)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: MoltisTokens.Space.sm) {
                    ForEach(emojiChoices, id: \.self) { choice in
                        Button { emoji = choice } label: {
                            Text(choice)
                                .font(.title2)
                                .frame(width: 40, height: 40)
                                .background(
                                    emoji == choice
                                        ? activeThemeColor.opacity(0.24)
                                        : Color(uiColor: .tertiarySystemFill),
                                    in: Circle()
                                )
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xxs)
            }
        }
    }

    var themePickerRow: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            Text("Theme Tint").font(.caption).foregroundStyle(.secondary)
            HStack(spacing: MoltisTokens.Space.md) {
                ForEach(PersonaThemeOption.all) { option in
                    Button { selectedTheme = option.id } label: {
                        Circle()
                            .fill(option.color)
                            .frame(width: 30, height: 30)
                            .overlay {
                                if selectedTheme == option.id {
                                    Image(systemName: "checkmark")
                                        .font(.caption.weight(.bold))
                                        .foregroundStyle(.white)
                                }
                            }
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(option.label)
                }
            }
            .padding(.vertical, MoltisTokens.Space.xxs)
        }
    }

    var voiceSection: some View {
        Section("Voice & Wake Word") {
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

            HStack {
                Text("Text-to-Speech")
                Spacer()
                Text(
                    assistantStore.voice.ttsEnabled
                        ? (assistantStore.voice.ttsProvider ?? "Enabled")
                        : "On-device fallback"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }

            HStack {
                Text("Speech-to-Text")
                Spacer()
                Text(
                    assistantStore.voice.sttEnabled
                        ? (assistantStore.voice.sttProvider ?? "Enabled")
                        : "Apple Speech"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
    }

    var soulSection: some View {
        Section {
            if assistantStore.isLoadingSoul && !assistantStore.soulLoaded {
                HStack(spacing: MoltisTokens.Space.md) {
                    ProgressView().controlSize(.small)
                    Text("Loading SOUL.md from gateway…")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
            } else if let loadError = assistantStore.soulLoadError, !assistantStore.soulLoaded {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
                    Text(loadError)
                        .font(.footnote)
                        .foregroundStyle(MoltisTokens.StatusInk.blocked)
                    Button("Retry Loading SOUL.md") {
                        Task {
                            await assistantStore.refreshSoul()
                            if assistantStore.soulLoaded { soulText = assistantStore.soulText }
                        }
                    }
                    .font(.subheadline.weight(.semibold))
                }
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        ForEach(PersonaSoulTemplate.all) { template in
                            Button { soulText = template.body } label: {
                                Text(template.title)
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(activeThemeColor)
                                    .padding(.horizontal, MoltisTokens.Space.lg)
                                    .padding(.vertical, MoltisTokens.Space.sm)
                                    .background(activeThemeColor.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, MoltisTokens.Space.xxs)
                }

                TextEditor(text: $soulText).font(.body).frame(minHeight: 150)

                Button {
                    Task { await assistantStore.updateSoul(soulText) }
                } label: {
                    HStack {
                        if assistantStore.actionInFlight.contains("soul-save") {
                            ProgressView().controlSize(.small)
                        }
                        Text("Save SOUL.md").font(.subheadline.weight(.semibold))
                    }
                }
                .disabled(
                    !connectionStore.state.isConnected
                        || !assistantStore.soulLoaded
                        || assistantStore.isLoadingSoul
                        || assistantStore.actionInFlight.contains("soul-save")
                )
            }
        } header: {
            Text("Personality (SOUL.md)")
        } footer: {
            Text("Shapes how your assistant speaks, summarizes, and prioritizes across chat and voice.")
        }
    }

    @ViewBuilder
    var feedbackSection: some View {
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
