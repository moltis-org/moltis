import SwiftUI

/// Install and sign in to ACP coding agents (Claude Code, Gemini CLI, Codex…)
/// on the gateway host, so memberships can be used from this iPhone.
struct CodingAgentsSettingsView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var store: CodingAgentStore

    private var online: Bool { connectionStore.isDemoMode || connectionStore.state.isConnected }

    var body: some View {
        List {
            if !online {
                Section {
                    Label("Connect to your gateway to manage coding agents.", systemImage: "wifi.slash")
                        .foregroundStyle(.secondary)
                }
            }

            Section {
                if store.unsupported {
                    Text("Update Moltis on your gateway to install or sign in to coding agents from this iPhone.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else if !store.agents.isEmpty {
                    ForEach(store.agents) { agent in
                        CodingAgentRow(
                            agent: agent, isStarting: store.startingInstalls.contains(agent.id), enabled: online
                        )
                    }
                } else if store.isLoading || !store.hasLoaded {
                    HStack(spacing: MoltisTokens.Space.md) {
                        ProgressView().controlSize(.small)
                        Text("Checking coding agents…").foregroundStyle(.secondary)
                    }
                } else {
                    Text("This gateway does not offer any coding agents.")
                        .foregroundStyle(.secondary)
                }
            } header: {
                Text("Agents on \(connectionStore.agentName ?? "your gateway")")
            } footer: {
                if !store.unsupported {
                    Text(
                        "Agents run on your gateway host. Sign in with your Claude, Gemini, ChatGPT or Copilot "
                            + "plan, then pick the agent from a chat's model picker."
                    )
                }
            }

            InlineFeedbackSection(status: nil, error: store.problem)
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Coding Agents")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await store.refresh() }
        .task(id: connectionStore.state.isConnected) { await store.follow() }
        .sheet(
            isPresented: Binding(
                get: { store.authAgentID != nil },
                set: { if !$0 { store.dismissAuthSheet() } }
            )
        ) {
            CodingAgentAuthSheet()
                .environmentObject(store)
        }
    }
}

struct CodingAgentRow: View {
    @EnvironmentObject var store: CodingAgentStore
    let agent: ManagedAgent
    let isStarting: Bool
    let enabled: Bool

    private var installing: Bool { agent.isInstalling || isStarting }

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            HStack(spacing: MoltisTokens.Space.lg) {
                SettingsIcon(symbol: "terminal.fill", color: iconColor)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text(agent.name).font(.body.weight(.semibold))
                        if let version = agent.version, !version.isEmpty {
                            Text(version).font(.caption.monospaced()).foregroundStyle(.secondary)
                        }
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

    private var iconColor: Color {
        switch agent.status {
        case .ready: MoltisTokens.Status.idle
        case .installFailed: MoltisTokens.Status.blocked
        case .installing, .signingIn, .signInRequired: MoltisTokens.Status.working
        case .notInstalled: MoltisTokens.Status.unknown
        }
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
                Button(agent.authenticated ? "Re-auth" : "Sign In") { store.openAuth(for: agent) }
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
