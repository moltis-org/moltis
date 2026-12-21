import SwiftUI

/// Memberships first (coding agents signed in with ChatGPT, Claude, Antigravity, Copilot…),
/// then gateway-native provider sign-ins, API keys and local providers.
struct ModelProvidersSettingsView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var providerStore: ProviderStore
    @EnvironmentObject var codingAgentStore: CodingAgentStore

    var onNavigate: (AccountRoute) -> Void = { _ in }

    @State private var showAddKey = false
    @State private var editingProvider: GatewayProvider?
    @State private var pendingRemoval: GatewayProvider?
    @State private var presentsAgentAuth = false

    private var groups: ProviderGroups { providerStore.groups }
    private var canEdit: Bool { connectionStore.isDemoMode || connectionStore.state.isConnected }

    var body: some View {
        List {
            if !connectionStore.isDemoMode, !connectionStore.state.isConnected {
                Section {
                    Label("Connect to your gateway to manage providers.", systemImage: "wifi.slash")
                        .foregroundStyle(.secondary)
                }
            }

            if providerStore.isLoading, !providerStore.hasLoaded {
                Section {
                    HStack(spacing: MoltisTokens.Space.md) {
                        ProgressView().controlSize(.small)
                        Text("Loading providers…").foregroundStyle(.secondary)
                    }
                }
            }

            agentMembershipsSection
            providerOAuthSection
            apiKeysSection
            localSection

            InlineFeedbackSection(status: providerStore.statusMessage, error: providerStore.errorMessage)
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Model Providers")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            if !providerStore.hasLoaded { await providerStore.load() }
        }
        .task(id: connectionStore.state.isConnected) { await codingAgentStore.follow() }
        .refreshable {
            async let providers: Void = providerStore.load()
            async let agents: Void = codingAgentStore.refresh()
            _ = await (providers, agents)
        }
        .codingAgentAuthSheet(isPresented: $presentsAgentAuth, store: codingAgentStore)
        .sheet(
            item: $providerStore.signIn,
            onDismiss: { providerStore.cancelSignIn() },
            content: { _ in MembershipSignInSheet().environmentObject(providerStore) }
        )
        .sheet(isPresented: $showAddKey) {
            AddAPIKeySheet(providers: groups.addableAPIKeys(matching: ""))
                .environmentObject(providerStore)
                .environmentObject(connectionStore)
        }
        .sheet(item: $editingProvider) { provider in
            NavigationStack {
                APIKeyFormView(provider: provider, onSaved: { editingProvider = nil })
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel") { editingProvider = nil }
                        }
                    }
            }
            .environmentObject(providerStore)
            .environmentObject(connectionStore)
            .presentationDetents([.medium, .large])
        }
        .confirmationDialog(
            pendingRemoval.map(removalTitle) ?? "",
            isPresented: Binding(get: { pendingRemoval != nil }, set: { if !$0 { pendingRemoval = nil } }),
            titleVisibility: .visible,
            presenting: pendingRemoval
        ) { provider in
            Button(provider.authType == .oauth ? "Sign Out" : "Remove Key", role: .destructive) {
                Task { await providerStore.remove(provider: provider) }
            }
        } message: { provider in
            Text("Models from \(provider.title) stop working on this gateway until you add it again.")
        }
    }
}

// MARK: - Sections

extension ModelProvidersSettingsView {
    @ViewBuilder
    private var agentMembershipsSection: some View {
        let memberships = codingAgentStore.groups.memberships
        Section {
            if memberships.isEmpty {
                membershipPlaceholder
            }
            ForEach(memberships) { agent in
                MembershipAgentRow(
                    agent: agent,
                    isStarting: codingAgentStore.startingInstalls.contains(agent.id),
                    enabled: canEdit
                ) {
                    presentsAgentAuth = true
                    Task { await codingAgentStore.beginMembership(agent) }
                }
            }
        } header: {
            Text("Memberships")
        } footer: {
            Text(
                "Use a subscription you already pay for instead of an API key. "
                    + "Each one signs in a coding agent on your gateway; pick it from a chat's model picker."
            )
        }
    }

    @ViewBuilder
    private var membershipPlaceholder: some View {
        if codingAgentStore.unsupported {
            Text("Update Moltis on your gateway to sign in with ChatGPT, Claude or Antigravity from this iPhone.")
                .font(.footnote)
                .foregroundStyle(.secondary)
        } else if !codingAgentStore.hasLoaded || codingAgentStore.isLoading {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text("Checking memberships…").foregroundStyle(.secondary)
            }
        } else {
            Text("This gateway does not offer membership sign-in.")
                .foregroundStyle(.secondary)
        }
    }

    @ViewBuilder
    private var providerOAuthSection: some View {
        if !groups.memberships.isEmpty {
            providerOAuthRows
        }
    }

    private var providerOAuthRows: some View {
        Section {
            ForEach(groups.memberships) { provider in
                Button {
                    Task { await providerStore.startSignIn(provider) }
                } label: {
                    HStack(spacing: MoltisTokens.Space.md) {
                        SettingsRowLabel(
                            title: provider.title,
                            symbol: provider.symbol,
                            color: provider.configured
                                ? MoltisTokens.Status.idle : GatewaySettingsCategory.assistant.tint
                        )
                        if provider.configured {
                            ProviderStatePill(configured: true, label: "Signed in")
                        } else {
                            Text("Sign In")
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(MoltisTokens.Brand.accentInk)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .tint(.primary)
                .disabled(!canEdit)
                .swipeActions {
                    if provider.configured {
                        Button("Sign Out", role: .destructive) { pendingRemoval = provider }
                    }
                }
                .contextMenu {
                    Button(provider.configured ? "Sign In Again" : "Sign In", systemImage: "person.badge.key") {
                        Task { await providerStore.startSignIn(provider) }
                    }
                    if provider.configured {
                        Button("Sign Out", systemImage: "rectangle.portrait.and.arrow.right", role: .destructive) {
                            pendingRemoval = provider
                        }
                    }
                }
            }
        } header: {
            Text("Use Membership as a Model Provider")
        } footer: {
            Text(
                "Lets Moltis's own assistant use the subscription directly, without a coding agent. "
                    + "ChatGPT and Copilot only."
            )
        }
    }

    @ViewBuilder
    private var apiKeysSection: some View {
        Section {
            ForEach(groups.configuredAPIKeys) { provider in
                Button {
                    editingProvider = provider
                } label: {
                    HStack(spacing: MoltisTokens.Space.md) {
                        SettingsRowLabel(
                            title: provider.title,
                            symbol: provider.symbol,
                            color: MoltisTokens.Status.idle,
                            subtitle: provider.isCustom ? "Custom endpoint" : nil
                        )
                        ProviderStatePill(configured: true, label: "Active")
                    }
                    .contentShape(Rectangle())
                }
                .tint(.primary)
                .disabled(!canEdit || provider.isCustom)
                .swipeActions {
                    Button("Remove", role: .destructive) { pendingRemoval = provider }
                }
                .contextMenu {
                    if !provider.isCustom {
                        Button("Rotate Key", systemImage: "arrow.triangle.2.circlepath") { editingProvider = provider }
                    }
                    Button("Remove", systemImage: "trash", role: .destructive) { pendingRemoval = provider }
                }
            }

            Button {
                showAddKey = true
            } label: {
                Label("Add API Key", systemImage: "plus.circle.fill")
            }
            .disabled(!canEdit || groups.apiKeys.isEmpty)
        } header: {
            Text("API Keys")
        } footer: {
            Text(
                connectionStore.isDemoMode
                    ? "In Demo Mode, API keys are never transmitted or persisted."
                    : "Keys are sent directly to your gateway and never stored on this iPhone. "
                    + "Swipe a provider to remove it."
            )
        }
    }

    @ViewBuilder
    private var localSection: some View {
        if !groups.local.isEmpty {
            Section {
                ForEach(groups.local) { provider in
                    HStack(spacing: MoltisTokens.Space.md) {
                        SettingsRowLabel(
                            title: provider.title,
                            symbol: provider.symbol,
                            color: provider.configured ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown
                        )
                        ProviderStatePill(
                            configured: provider.configured, label: provider.configured ? "Active" : "Off"
                        )
                    }
                }
            } header: {
                Text("Local Models")
            } footer: {
                Text("Local model servers run next to your gateway. Configure them from the web UI.")
            }
        }
    }

    private func removalTitle(_ provider: GatewayProvider) -> String {
        provider.authType == .oauth ? "Sign out of \(provider.title)?" : "Remove the \(provider.title) key?"
    }
}

struct ProviderStatePill: View {
    let configured: Bool
    let label: String

    var body: some View {
        StatusPill(
            text: label,
            color: configured ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown,
            ink: configured ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.unknown,
            look: configured ? .tinted : .neutral,
            symbol: configured ? "checkmark" : nil
        )
    }
}

/// Status and error rows for screens with their own store.
struct InlineFeedbackSection: View {
    let status: String?
    let error: String?

    var body: some View {
        if let status {
            Section {
                Label(status, systemImage: "checkmark.circle.fill")
                    .font(.subheadline)
                    .foregroundStyle(MoltisTokens.StatusInk.done)
            }
        }
        if let error {
            Section {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.subheadline)
                    .foregroundStyle(MoltisTokens.StatusInk.blocked)
            }
        }
    }
}
