import SwiftUI

struct AccountSettingsListView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var modelStore: ModelStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var assistantStore: AssistantStore
    @Environment(\.moltisExitDemo) private var exitDemo
    @Environment(\.moltisRaiseSheet) private var raiseSheet
    @Environment(\.dynamicTypeSize) private var typeSize

    var isSheet: Bool
    var usageSummary: AccountUsageSummary?
    var onOpenPair: () -> Void
    var onClose: (() -> Void)?
    var onOpenCloudDeploy: () -> Void
    var onNavigate: (AccountRoute) -> Void

    @State private var searchQuery = ""

    private var assistantEmoji: String {
        connectionStore.agentEmoji ?? authManager.activeServer?.displayEmoji ?? "\u{1F916}"
    }

    private var gatewayName: String {
        if connectionStore.isDemoMode {
            return assistantStore.identity.name
        }
        return authManager.activeServer?.name ?? connectionStore.agentName ?? "Moltis"
    }

    private var summary: GatewaySettingsSummary {
        GatewaySettingsSummary(
            connectionStore: connectionStore,
            assistantStore: assistantStore,
            modelStore: modelStore
        )
    }

    private var connectionSubtitle: String {
        if connectionStore.isDemoMode {
            return "Demo Mode · Sample data"
        }
        let host = connectionStore.serverHost
        let status: String
        switch connectionStore.state {
        case .connected: status = "Online"
        case .connecting: status = "Connecting…"
        case .reconnecting: status = "Reconnecting…"
        case .revoked: status = "Access revoked"
        case .error: status = "Connection error"
        case .disconnected: status = "Offline"
        }
        if let host, !host.isEmpty {
            return "\(status) · \(host)"
        }
        let count = authManager.servers.count
        let gatewayWord = count == 1 ? "1 gateway" : "\(count) gateways"
        return "\(status) · \(gatewayWord)"
    }

    private var searchGroups: [SettingsSearchGroup] {
        SettingsSearchIndex.search(searchQuery)
    }

    var body: some View {
        List {
            if searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                gatewayHeaderSection
                contextualOrPinnedSection
                gatewayCategoriesSection
                thisIPhoneSection
                footerActionsSection
            } else {
                searchResultsSections
            }
        }
        .listStyle(.insetGrouped)
        .listSectionSpacing(.compact)
        .navigationTitle("Settings")
        .searchable(
            text: $searchQuery,
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: "Search settings"
        )
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button(action: onOpenPair) {
                    Image(systemName: "qrcode.viewfinder")
                }
                .accessibilityLabel("Pair a Gateway")
            }
            if isSheet, let onClose {
                ToolbarItem(placement: .topBarTrailing) {
                    Button(action: onClose) {
                        Image(systemName: "xmark")
                    }
                    .accessibilityLabel("Close")
                }
            }
        }
        .onChange(of: searchQuery) { _, updated in
            if !updated.isEmpty {
                raiseSheet?()
            }
        }
        .onChange(of: authManager.activeServer?.id) { _, _ in
            searchQuery = ""
        }
        .task {
            if connectionStore.state.isConnected, assistantStore.lastRefreshed == nil {
                await assistantStore.refreshAll()
            }
        }
    }
}

// MARK: - Landing sections

private extension AccountSettingsListView {
    var gatewayHeaderSection: some View {
        Section {
            Button { onNavigate(.servers) } label: {
                HStack(spacing: MoltisTokens.Space.lg) {
                    AccountAvatarView(
                        emoji: assistantEmoji,
                        dotState: GatewayConnectionDotState.from(connectionStore.state),
                        size: 46
                    )
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        Text(gatewayName)
                            .font(.headline)
                            .foregroundStyle(.primary)
                            .lineLimit(1)
                        Text(connectionSubtitle)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                        .accessibilityHidden(true)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if !authManager.servers.isEmpty || !connectionStore.isDemoMode {
                GatewaysStrip(
                    servers: authManager.servers,
                    activeServerId: authManager.activeServer?.id,
                    connectionState: connectionStore.state,
                    onSelectServer: { server in
                        guard server.hasCredential else { return }
                        authManager.switchServer(server)
                    },
                    onDeployCloud: onOpenCloudDeploy
                )
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
            }
        }
    }

    @ViewBuilder
    var contextualOrPinnedSection: some View {
        if !connectionStore.isDemoMode, !connectionStore.state.isConnected {
            Section {
                BannerCard(
                    symbol: "wifi.slash",
                    tint: MoltisTokens.Status.working,
                    title: "\(gatewayName) is offline",
                    message: "Gateway settings show saved values until you reconnect. App Preferences stay available."
                )
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
            }
        } else if summary.needsProviderSetup {
            Section {
                BannerCard(
                    symbol: "key.fill",
                    tint: MoltisTokens.Brand.accent,
                    title: "Connect a model provider",
                    message: "\(gatewayName) is online. Add an API key so it can reply to your messages.",
                    primary: MoltisSurfaceAction(label: "Set Up Provider") {
                        onNavigate(.modelProviders)
                    }
                )
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
            }
        } else {
            Section("Pinned") {
                let layout = typeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(spacing: MoltisTokens.Space.md))
                    : AnyLayout(HStackLayout(spacing: MoltisTokens.Space.md))
                layout {
                    Button { onNavigate(.modelPicker) } label: {
                        SettingsPinLabel(
                            title: "Chat Model",
                            value: summary.shortModelName,
                            symbol: "sparkles",
                            tint: GatewaySettingsCategory.assistant.tint
                        )
                    }
                    .buttonStyle(.plain)
                    .disabled(!connectionStore.canChangeModel)

                    Button { onNavigate(.category(.automation)) } label: {
                        SettingsPinLabel(
                            title: "Next Run",
                            value: summary.nextRunValue,
                            symbol: "calendar",
                            tint: MoltisTokens.StatusInk.done
                        )
                    }
                    .buttonStyle(.plain)
                }
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
            }
        }
    }

    var gatewayCategoriesSection: some View {
        Section("\(gatewayName) · Gateway settings") {
            ForEach(GatewaySettingsCategory.allCases) { category in
                SettingsActionRow(
                    title: category.title,
                    detail: summary.summary(for: category),
                    symbol: category.symbol,
                    color: category.tint
                ) {
                    onNavigate(.category(category))
                }
                .accessibilityIdentifier("settings-category-\(category.rawValue)")
            }
        }
    }

    var thisIPhoneSection: some View {
        Section("This iPhone") {
            SettingsActionRow(
                title: "App Preferences",
                detail: nil,
                symbol: "iphone",
                color: .indigo,
                subtitle: "Alerts, appearance, Face ID & more"
            ) {
                onNavigate(.appPreferences)
            }
            .accessibilityIdentifier("settings-app-preferences")
        }
    }

    var footerActionsSection: some View {
        Section {
            SettingsActionRow(
                title: "Manage Gateways",
                detail: "\(authManager.servers.count)",
                symbol: "server.rack",
                color: MoltisTokens.Status.unknown
            ) { onNavigate(.servers) }

            SettingsActionRow(
                title: "About Moltis",
                detail: nil,
                symbol: "info.circle.fill",
                color: MoltisTokens.spacePalette[5]
            ) { onNavigate(.about) }

            if connectionStore.isDemoMode {
                Button("Exit Demo Mode", role: .destructive) {
                    onClose?()
                    exitDemo?()
                }
            } else if !connectionStore.state.isDisconnected {
                Button("Disconnect", role: .destructive) {
                    onClose?()
                    authManager.disconnect()
                }
            }
        }
    }

    @ViewBuilder
    var searchResultsSections: some View {
        if searchGroups.isEmpty {
            ContentUnavailableView.search(text: searchQuery)
        } else {
            ForEach(searchGroups) { group in
                Section(group.section.title) {
                    ForEach(group.items) { item in
                        SettingsActionRow(
                            title: item.title,
                            detail: nil,
                            symbol: item.symbol,
                            color: group.section.tint,
                            subtitle: item.subtitle
                        ) {
                            onNavigate(item.route)
                        }
                    }
                }
            }
        }
    }
}
