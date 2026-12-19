import SwiftUI

/// Sheprd-inspired minimal start screen with instant nearby Moltis discovery:
/// a calm hero + Liquid Glass action stack, paired with an AirPods-style
/// floating proximity card that rises the moment a running Moltis gateway is
/// spotted on the local network.
struct ConnectView: View {
    let reviewInvitation: (String) -> Void

    @Environment(\.openURL) private var openURL
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject private var cloudDeploy: CloudDeployModel
    @EnvironmentObject private var bonjourBrowser: BonjourBrowser

    @State private var showingCloudDeploy = false
    @State private var showingPairSheet = false
    @State private var showingManualURL = false
    @State private var showingSavedServers = false
    @State private var proximitySelection = NearbyProximitySelection()
    @State private var serverTrustStates: [String: ServerTrustState] = [:]
    @State private var serverPublicIdentity: [String: ServerPublicIdentity] = [:]

    private var activeNearbyServer: DiscoveredServer? {
        guard !showingCloudDeploy, !showingPairSheet, !showingManualURL, !showingSavedServers else {
            return nil
        }
        return proximitySelection.activeServer(in: bonjourBrowser.servers)
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            welcomeContent
                .blur(radius: activeNearbyServer == nil ? 0 : 2.5)
                .opacity(activeNearbyServer == nil ? 1 : 0.45)
                .allowsHitTesting(activeNearbyServer == nil)

            if let server = activeNearbyServer {
                Color.black.opacity(0.32)
                    .ignoresSafeArea()
                    .onTapGesture {
                        withAnimation(.spring(duration: 0.35)) {
                            proximitySelection.dismissAll(in: bonjourBrowser.servers)
                        }
                    }
                    .transition(.opacity)

                NearbyProximityCard(
                    servers: bonjourBrowser.servers,
                    activeServer: server,
                    identityFor: { serverPublicIdentity[$0.id] },
                    trustState: trustState(for: server),
                    onSelectServer: { picked in
                        withAnimation(.snappy) {
                            proximitySelection.select(picked.id)
                        }
                    },
                    onRefreshTrust: {
                        await refreshNearbyServerTrustStates(force: true)
                    },
                    onDismiss: {
                        withAnimation(.spring(duration: 0.35)) {
                            proximitySelection.dismissAll(in: bonjourBrowser.servers)
                        }
                    }
                )
                .id(server.id)
            }
        }
        .background(Color(uiColor: .systemBackground).ignoresSafeArea())
        .animation(.spring(duration: 0.4), value: activeNearbyServer?.id)
        .sheet(isPresented: $showingCloudDeploy) {
            CloudDeployView()
                .environmentObject(cloudDeploy)
                .environmentObject(authManager)
        }
        .sheet(isPresented: $showingPairSheet) {
            PairExistingSheet(
                identityFor: { serverPublicIdentity[$0.id] },
                trustStateFor: { trustState(for: $0) },
                onSelectNearby: { server in
                    withAnimation(.spring(duration: 0.4)) {
                        proximitySelection.reopen(selecting: server.id)
                    }
                },
                onSubmitInvitation: reviewInvitation,
                onOpenManualURL: { showingManualURL = true }
            )
            .environmentObject(bonjourBrowser)
        }
        .sheet(isPresented: $showingManualURL) {
            ManualServerSheet()
                .environmentObject(authManager)
        }
        .sheet(isPresented: $showingSavedServers) {
            savedServersSheet
        }
        .onAppear {
            bonjourBrowser.start()
            proximitySelection.reconcile(with: bonjourBrowser.servers)
            Task {
                await refreshNearbyMetadata(force: true)
            }
        }
        .onChange(of: bonjourBrowser.servers.map(\.id)) { _, _ in
            proximitySelection.reconcile(with: bonjourBrowser.servers)
            Task {
                await refreshNearbyMetadata(force: false)
            }
        }
    }

    private var welcomeContent: some View {
        VStack(spacing: MoltisTokens.Space.lg) {
            Spacer(minLength: MoltisTokens.Space.xxxl)

            brandGlyph

            VStack(spacing: MoltisTokens.Space.sm) {
                Text("Get started with Moltis")
                    .font(.title2.bold())
                    .multilineTextAlignment(.center)
                Text(
                    "Connect to a Moltis running nearby, pair by QR, "
                        + "or deploy your own cloud assistant in ~2 minutes."
                )
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 320)
            }

            nearbyStatusPill
                .padding(.top, MoltisTokens.Space.xs)

            actionStack
                .padding(.top, MoltisTokens.Space.md)

            Spacer(minLength: MoltisTokens.Space.xxxl)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(.horizontal, MoltisTokens.Space.xxxl)
    }

    private var brandGlyph: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .fill(
                    LinearGradient(
                        colors: [MoltisTokens.Brand.accent, MoltisTokens.Brand.accentSolid],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
                .shadow(color: MoltisTokens.Brand.accent.opacity(0.32), radius: 16, y: 8)
            Image(systemName: "sparkles")
                .font(.system(size: 28, weight: .semibold))
                .foregroundStyle(.white)
        }
        .frame(width: 64, height: 64)
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private var nearbyStatusPill: some View {
        if bonjourBrowser.localNetworkBlocked {
            Button {
                if let settingsURL = URL(string: UIApplication.openSettingsURLString) {
                    openURL(settingsURL)
                }
            } label: {
                StatusPill(
                    text: "Local Network off · Open Settings",
                    color: MoltisTokens.Status.working,
                    ink: MoltisTokens.StatusInk.working,
                    look: .tinted,
                    symbol: "wifi.exclamationmark"
                )
            }
            .buttonStyle(.plain)
        } else if !bonjourBrowser.servers.isEmpty {
            let count = bonjourBrowser.servers.count
            let label = count == 1
                ? "1 Moltis nearby · Tap to connect"
                : "\(count) Moltis nearby · Tap to connect"
            Button {
                withAnimation(.spring(duration: 0.4)) {
                    proximitySelection.reopen()
                }
            } label: {
                StatusPill(
                    text: label,
                    color: MoltisTokens.Status.idle,
                    ink: MoltisTokens.StatusInk.idle,
                    look: .tinted,
                    symbol: "wifi"
                )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("connect-nearby-pill")
        } else {
            HStack(spacing: MoltisTokens.Space.sm) {
                ProgressView()
                    .controlSize(.mini)
                    .tint(MoltisTokens.Brand.accent)
                Text("Looking for Moltis nearby…")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, 6)
            .background(.fill.tertiary, in: Capsule())
            .accessibilityIdentifier("connect-scanning-pill")
        }
    }

    private var actionStack: some View {
        VStack(spacing: MoltisTokens.Space.lg) {
            Button {
                showingCloudDeploy = true
            } label: {
                cloudDeployButtonLabel
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .accessibilityIdentifier("connect-deploy-cloud")

            Button {
                showingPairSheet = true
            } label: {
                Label("Pair an Existing Moltis", systemImage: "qrcode.viewfinder")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.secondary)
            .accessibilityIdentifier("connect-pair-existing")

            if !authManager.servers.isEmpty {
                Button {
                    showingSavedServers = true
                } label: {
                    Label(
                        "Saved Gateways (\(authManager.servers.count))",
                        systemImage: "server.rack"
                    )
                    .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.secondary)
                .accessibilityIdentifier("connect-saved-servers")
            }

            Button("Connect by URL…") {
                showingManualURL = true
            }
            .buttonStyle(.plain)
            .font(.footnote.weight(.medium))
            .foregroundStyle(.secondary)
            .padding(.top, MoltisTokens.Space.xs)
            .accessibilityIdentifier("connect-manual-url")
        }
        .controlSize(.large)
        .frame(maxWidth: 300)
    }
}

extension ConnectView {
    @ViewBuilder
    private var cloudDeployButtonLabel: some View {
        if cloudDeploy.isDeploying {
            HStack(spacing: MoltisTokens.Space.sm) {
                ProgressView()
                    .controlSize(.small)
                    .tint(.white)
                Text("Deploying… \(cloudDeploy.elapsedSeconds)s")
                    .monospacedDigit()
            }
        } else if cloudDeploy.completedServerName != nil {
            Label("Finish Cloud Setup", systemImage: "checkmark.circle.fill")
        } else {
            Label("Deploy Cloud Assistant", systemImage: "cloud.bolt.fill")
        }
    }

    private var savedServersSheet: some View {
        NavigationStack {
            List {
                Section("Saved Gateways") {
                    ServerListView()
                }
            }
            .navigationTitle("Saved Gateways")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { showingSavedServers = false }
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func trustState(for server: DiscoveredServer) -> ServerTrustState {
        serverTrustStates[server.id] ?? .unknown
    }

    private func refreshNearbyMetadata(force: Bool) async {
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await refreshNearbyServerTrustStates(force: force) }
            group.addTask { await refreshNearbyServerPublicIdentity(force: force) }
        }
    }

    private func refreshNearbyServerTrustStates(force: Bool) async {
        let servers = bonjourBrowser.servers
        let visibleIDs = Set(servers.map(\.id))
        serverTrustStates = serverTrustStates.filter { visibleIDs.contains($0.key) }

        for server in servers {
            if !force {
                let existing = trustState(for: server)
                if existing == .trusted || existing == .needsCA || existing == .checking {
                    continue
                }
            }

            serverTrustStates[server.id] = .checking
            serverTrustStates[server.id] = await detectTrustState(for: server)
        }
    }

    private func refreshNearbyServerPublicIdentity(force: Bool) async {
        let servers = bonjourBrowser.servers
        let visibleIDs = Set(servers.map(\.id))
        serverPublicIdentity = serverPublicIdentity.filter { visibleIDs.contains($0.key) }

        for server in servers {
            if !force, serverPublicIdentity[server.id] != nil {
                continue
            }
            guard let serverURL = server.url else {
                continue
            }

            let identity = await authManager.fetchPublicIdentity(url: serverURL)
            guard let identity else {
                continue
            }

            serverPublicIdentity[server.id] = identity
            authManager.updateServerEmoji(identity.normalizedEmoji, forURL: serverURL)
        }
    }

    private func detectTrustState(for server: DiscoveredServer) async -> ServerTrustState {
        guard let serverURL = server.url else { return .unavailable }

        var components = URLComponents(url: serverURL, resolvingAgainstBaseURL: false)
        components?.path = "/api/auth/status"

        guard let statusURL = components?.url else {
            return .unavailable
        }

        var request = URLRequest(url: statusURL)
        request.httpMethod = "GET"
        request.timeoutInterval = 4

        do {
            let (_, response) = try await URLSession.shared.data(for: request)
            return response is HTTPURLResponse ? .trusted : .unavailable
        } catch {
            if ConnectURLHelper.isCertificateTrustError(error) {
                return .needsCA
            }
            return .unavailable
        }
    }
}
