import SwiftUI

// MARK: - Optional environment bridges for sibling tabs

private struct OptionalAssistantStoreKey: EnvironmentKey {
    static let defaultValue: AssistantStore? = nil
}

private struct OpenMoltisTalkKey: EnvironmentKey {
    static let defaultValue: (() -> Void)? = nil
}

extension EnvironmentValues {
    var moltisAssistantStore: AssistantStore? {
        get { self[OptionalAssistantStoreKey.self] }
        set { self[OptionalAssistantStoreKey.self] = newValue }
    }

    var moltisOpenTalk: (() -> Void)? {
        get { self[OpenMoltisTalkKey.self] }
        set { self[OpenMoltisTalkKey.self] = newValue }
    }
}

// MARK: - Prompt Title Ribbon

struct PromptTitleRibbonView: View {
    let showsDrawerButton: Bool
    let showsSettingsButton: Bool
    let modelName: String
    let providerName: String?
    let canChangeModel: Bool
    let spaceName: String?
    let onOpenDrawer: () -> Void
    let onOpenModelPicker: () -> Void
    let onOpenTalk: () -> Void
    let onOpenSettings: () -> Void

    var body: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            if showsDrawerButton {
                circleButton(systemImage: "line.3.horizontal", label: "Open sessions", action: onOpenDrawer)
            }

            HStack(spacing: MoltisTokens.Space.md) {
                modelButton

                if let spaceName, !spaceName.isEmpty {
                    spaceBadge(spaceName)
                }

                Spacer(minLength: 0)

                talkButton
            }
            .padding(.leading, MoltisTokens.Space.lg)
            .padding(.trailing, MoltisTokens.Space.sm)
            .padding(.vertical, MoltisTokens.Space.sm)
            .frame(maxWidth: .infinity, minHeight: MoltisTokens.Size.composerButton)
            .moltisGlassCapsule()
            .overlay {
                Capsule()
                    .stroke(Color.primary.opacity(0.08), lineWidth: 0.75)
            }

            if showsSettingsButton {
                circleButton(systemImage: "gearshape", label: "Settings", action: onOpenSettings)
            }
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.top, MoltisTokens.Space.sm)
        .padding(.bottom, MoltisTokens.Space.sm)
    }

    private var modelButton: some View {
        Button(action: onOpenModelPicker) {
            HStack(spacing: MoltisTokens.Space.sm) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(modelName)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    if let providerName, !providerName.isEmpty {
                        Text(providerName)
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
                if canChangeModel {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!canChangeModel)
        .accessibilityLabel("Active model: \(modelName)")
    }

    private func spaceBadge(_ name: String) -> some View {
        let tint = MoltisTokens.spaceTint(for: name)
        return HStack(spacing: MoltisTokens.Space.xs) {
            Circle()
                .fill(tint)
                .frame(width: 6, height: 6)
            Text(name)
                .font(.caption2.weight(.semibold))
                .foregroundStyle(.primary)
                .lineLimit(1)
        }
        .padding(.horizontal, MoltisTokens.Space.md)
        .padding(.vertical, MoltisTokens.Space.xs)
        .background(tint.opacity(MoltisTokens.Opacity.tint), in: Capsule())
    }

    private var talkButton: some View {
        Button(action: onOpenTalk) {
            HStack(spacing: MoltisTokens.Space.xs) {
                Image(systemName: "waveform")
                    .font(.caption.weight(.semibold))
                Text("Talk")
                    .font(.caption.weight(.semibold))
            }
            .foregroundStyle(MoltisTokens.Brand.accentInk)
            .padding(.horizontal, MoltisTokens.Space.md)
            .padding(.vertical, MoltisTokens.Space.sm)
            .background(
                MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint),
                in: Capsule()
            )
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Start Voice Talk")
    }

    private func circleButton(
        systemImage: String,
        label: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.primary)
                .frame(
                    width: MoltisTokens.Size.composerButton,
                    height: MoltisTokens.Size.composerButton
                )
                .moltisGlassCircle()
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

// MARK: - Pinned Prompt Sticky Pill

struct PinnedPromptPill: View {
    let prompt: String
    let onTap: () -> Void

    var body: some View {
        Button(action: onTap) {
            HStack(spacing: MoltisTokens.Space.sm) {
                Image(systemName: "arrow.up")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(MoltisTokens.Brand.accentInk)
                Text(prompt)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.sm)
            .moltisGlassCapsule()
            .overlay {
                Capsule()
                    .stroke(Color.primary.opacity(0.10), lineWidth: 0.75)
            }
            .shadow(color: .black.opacity(0.10), radius: 8, x: 0, y: 3)
        }
        .buttonStyle(.plain)
        .padding(.horizontal, MoltisTokens.Space.xxxl)
        .accessibilityLabel("Jump to last prompt: \(prompt)")
    }
}

// MARK: - Standalone sessions drawer

struct ChatSessionsDrawerView: View {
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var chatStore: ChatStore

    let onClose: () -> Void

    @State private var projectTarget: String?
    @State private var projectName = ""
    @State private var sessionSearchText = ""
    @State private var searchDebounceTask: Task<Void, Never>?

    private var visibleSessions: [ChatSession] {
        sessionStore.sessions.filter { !$0.archived }
    }

    var body: some View {
        VStack(spacing: 0) {
            drawerHeader
            searchField
            sessionList
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(.regularMaterial)
        .shadow(color: .black.opacity(0.2), radius: 20, x: 0, y: 8)
        .alert("New project", isPresented: Binding(
            get: { projectTarget != nil }, set: { if !$0 { projectTarget = nil } }
        ), presenting: projectTarget) { key in
            TextField("Project name", text: $projectName)
            Button("Cancel", role: .cancel) { projectName = "" }
            Button("Create and move") {
                Task { [projectName] in await sessionStore.organize(key, newProject: projectName) }
                projectName = ""
            }.disabled(projectName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .alert("Could not update chat", isPresented: Binding(
            get: { sessionStore.organizationError != nil }, set: { if !$0 { sessionStore.organizationError = nil } }
        )) { Button("OK") {} } message: { Text(sessionStore.organizationError ?? "") }
        .onAppear {
            Task { await sessionStore.loadSessions() }
        }
    }

    private var drawerHeader: some View {
        HStack {
            Menu {
                ForEach(authManager.servers) { server in
                    Button {
                        authManager.switchServer(server)
                    } label: {
                        let selected = server.id == authManager.activeServer?.id
                        Label(server.name, systemImage: selected ? "checkmark" : "server.rack")
                    }
                    .disabled(!server.hasCredential)
                }
            } label: {
                Label(authManager.activeServer?.name ?? "Sessions", systemImage: "server.rack")
                    .font(.headline)
            }
            .accessibilityLabel("Choose session server")
            Spacer()
            Button {
                createSession()
            } label: {
                Image(systemName: "plus")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)
                    .frame(width: 32, height: 32)
                    .background(.quaternary.opacity(0.5), in: Circle())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.top, 18)
        .padding(.bottom, 10)
    }

    private var searchField: some View {
        HStack(spacing: MoltisTokens.Space.sm) {
            Image(systemName: "magnifyingglass")
                .font(.subheadline)
                .foregroundStyle(.secondary)
            TextField("Search sessions", text: $sessionSearchText)
                .font(.subheadline)
                .textInputAutocapitalization(.never)
                .disableAutocorrection(true)
            if !sessionSearchText.isEmpty {
                Button {
                    sessionSearchText = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, 10)
        .background(Color(uiColor: .systemGray5))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.bottom, MoltisTokens.Space.lg)
        .onChange(of: sessionSearchText) { _, query in
            searchDebounceTask?.cancel()
            let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
            searchDebounceTask = Task {
                if !trimmed.isEmpty {
                    try? await Task.sleep(for: .milliseconds(300))
                    guard !Task.isCancelled else { return }
                }
                await sessionStore.searchSessions(query: trimmed)
            }
        }
    }

    private var sessionList: some View {
        ScrollView {
            LazyVStack(spacing: 2) {
                ForEach(visibleSessions) { session in
                    Button {
                        Task {
                            await chatStore.switchSession(key: session.key)
                            onClose()
                        }
                    } label: {
                        SessionRow(
                            session: session,
                            isActive: session.key == chatStore.currentSessionKey,
                            project: session.projectId.flatMap { sessionStore.projects[$0] }
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .contextMenu {
                        SessionActions(session: session) { projectTarget = session.key }
                    }
                }
            }
            .padding(.horizontal, MoltisTokens.Space.md)
        }
    }

    private func createSession() {
        Task {
            if let key = await sessionStore.createSession() {
                await chatStore.switchSession(key: key)
                await sessionStore.loadSessions()
            }
            onClose()
        }
    }
}
