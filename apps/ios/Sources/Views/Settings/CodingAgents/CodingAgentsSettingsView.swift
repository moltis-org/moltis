import SwiftUI

/// Install and sign in to ACP coding agents (Claude Code, Gemini CLI, Codex…)
/// on the gateway host, so memberships can be used from this iPhone.
struct CodingAgentsSettingsView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var store: CodingAgentStore

    @State private var presentsAuth = false

    private var online: Bool { connectionStore.isDemoMode || connectionStore.state.isConnected }
    private var groups: ManagedAgentGroups { store.groups }

    var body: some View {
        List {
            if !online {
                Section {
                    Label("Connect to your gateway to manage coding agents.", systemImage: "wifi.slash")
                        .foregroundStyle(.secondary)
                }
            }

            if store.unsupported {
                Section {
                    Text("Update Moltis on your gateway to install or sign in to coding agents from this iPhone.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            } else if store.agents.isEmpty {
                Section { emptyState }
            } else {
                agentSection(
                    groups.memberships,
                    title: "Memberships",
                    footer: "Sign in with a ChatGPT, Claude, Antigravity or Copilot plan you already pay for. "
                        + "Then pick the agent from a chat's model picker."
                )
                agentSection(
                    groups.others,
                    title: "Other Agents",
                    footer: "These agents use an API key or a sign-in on your gateway host."
                )
            }

            InlineFeedbackSection(status: nil, error: store.problem)
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Coding Agents")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await store.refresh() }
        .task(id: connectionStore.state.isConnected) { await store.follow() }
        .codingAgentAuthSheet(isPresented: $presentsAuth, store: store)
    }

    @ViewBuilder
    private func agentSection(_ agents: [ManagedAgent], title: String, footer: String) -> some View {
        if !agents.isEmpty {
            Section {
                ForEach(agents) { agent in
                    CodingAgentRow(
                        agent: agent, isStarting: store.startingInstalls.contains(agent.id), enabled: online
                    ) {
                        store.openAuth(for: agent)
                        presentsAuth = true
                    }
                }
            } header: {
                Text(title)
            } footer: {
                Text(footer)
            }
        }
    }

    @ViewBuilder
    private var emptyState: some View {
        if store.isLoading || !store.hasLoaded {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text("Checking coding agents…").foregroundStyle(.secondary)
            }
        } else {
            Text("This gateway does not offer any coding agents.")
                .foregroundStyle(.secondary)
        }
    }
}

extension View {
    /// Presents the agent sign-in sheet for the screen that asked for it. A per-screen
    /// flag keeps screens lower in the navigation stack from presenting it too.
    func codingAgentAuthSheet(isPresented: Binding<Bool>, store: CodingAgentStore) -> some View {
        sheet(
            isPresented: Binding(
                get: { isPresented.wrappedValue && store.authAgentID != nil },
                set: { presented in
                    guard !presented else { return }
                    isPresented.wrappedValue = false
                    store.dismissAuthSheet()
                }
            ),
            content: { CodingAgentAuthSheet().environmentObject(store) }
        )
    }
}

struct CodingAgentRow: View {
    @EnvironmentObject var store: CodingAgentStore
    let agent: ManagedAgent
    let isStarting: Bool
    let enabled: Bool
    let onOpenAuth: () -> Void

    private var installing: Bool { agent.isInstalling || isStarting }

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            HStack(spacing: MoltisTokens.Space.lg) {
                OnboardingBrandIcon(spec: agent.brandIcon, size: MoltisTokens.Size.settingsTile)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text(agent.name).font(.body.weight(.semibold))
                        if let version = agent.version, !version.isEmpty {
                            Text(version).font(.caption.monospaced()).foregroundStyle(.secondary)
                        }
                    }
                    if let membership = agent.membership {
                        Text(membership).font(.caption).foregroundStyle(.secondary)
                    }
                    badges
                }
                Spacer(minLength: MoltisTokens.Space.md)
                action
            }

            if installing {
                Text(agent.install.detail ?? "Installing \(agent.name)…")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else if agent.install.state == .failed, let detail = agent.install.detail, !detail.isEmpty {
                Label(detail, systemImage: "exclamationmark.triangle.fill")
                    .font(.caption)
                    .foregroundStyle(MoltisTokens.StatusInk.blocked)
                    .textSelection(.enabled)
            }
        }
        .padding(.vertical, MoltisTokens.Space.xxs)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder
    private var badges: some View {
        HStack(spacing: MoltisTokens.Space.xs) {
            if agent.installed {
                StatusPill(
                    text: "Installed", color: MoltisTokens.Status.idle, ink: MoltisTokens.StatusInk.idle,
                    look: .tinted, symbol: "checkmark"
                )
                if agent.auth?.isInProgress == true {
                    StatusPill(
                        text: "Signing in", color: MoltisTokens.Status.working,
                        ink: MoltisTokens.StatusInk.working, look: .tinted, symbol: "person.badge.key.fill"
                    )
                } else if agent.authenticated {
                    StatusPill(
                        text: "Signed in", color: MoltisTokens.Status.idle, ink: MoltisTokens.StatusInk.idle,
                        look: .tinted, symbol: "person.fill.checkmark"
                    )
                } else {
                    StatusPill(
                        text: "Sign in", color: MoltisTokens.Status.working,
                        ink: MoltisTokens.StatusInk.working, look: .tinted, symbol: "exclamationmark"
                    )
                }
            } else {
                StatusPill(
                    text: installing ? "Installing" : agent.status.label,
                    color: agent.install.state == .failed ? MoltisTokens.Status.blocked : MoltisTokens.Status.unknown,
                    ink: agent.install.state == .failed
                        ? MoltisTokens.StatusInk.blocked : MoltisTokens.StatusInk.unknown,
                    look: .neutral
                )
            }
        }
    }

    @ViewBuilder
    private var action: some View {
        if installing {
            ProgressView().controlSize(.small)
        } else if agent.installed {
            if !agent.authMethods.isEmpty || agent.loginHint != nil {
                Button(agent.authenticated ? "Re-auth" : "Sign In", action: onOpenAuth)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .tint(agent.authenticated ? .secondary : MoltisTokens.Brand.accent)
                    .disabled(!enabled)
            }
        } else if agent.installable {
            Button(agent.install.state == .failed ? "Retry" : "Install") {
                Task { await store.install(agent) }
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.small)
            .tint(MoltisTokens.Brand.accent)
            .disabled(!enabled)
        }
    }
}

/// Sheet hosting the sign-in card for the agent the person tapped.
struct CodingAgentAuthSheet: View {
    @EnvironmentObject var store: CodingAgentStore

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
                    if let name = store.authCompletedName {
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                            Label("Signed in to \(name)", systemImage: "checkmark.circle.fill")
                                .font(.headline)
                                .foregroundStyle(MoltisTokens.StatusInk.idle)
                            Text("\(name) is ready. Pick it from a chat's model picker.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            Button("Done") { store.dismissAuthSheet() }
                                .buttonStyle(.borderedProminent)
                                .tint(MoltisTokens.Brand.accent)
                        }
                        .padding(MoltisTokens.Space.xl)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md))
                    } else if let agent = store.currentAuthAgent {
                        CodingAgentAuthCard(agent: agent)
                    } else {
                        ProgressView("Loading sign-in options…").frame(maxWidth: .infinity).padding(.top, 40)
                    }

                    if let problem = store.problem {
                        Label(problem, systemImage: "exclamationmark.triangle.fill")
                            .font(.footnote)
                            .foregroundStyle(MoltisTokens.StatusInk.blocked)
                    }
                }
                .padding(MoltisTokens.Space.xl)
            }
            .background(Color(uiColor: .systemGroupedBackground))
            .navigationTitle(store.currentAuthAgent.map { "Sign in to \($0.name)" } ?? "Agent Sign-In")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { store.dismissAuthSheet() }
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}
