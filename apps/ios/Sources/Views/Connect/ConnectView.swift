import SwiftUI

/// Sheprd-inspired minimal start screen with instant nearby Moltis discovery:
/// a calm hero + Liquid Glass action stack, paired with an AirPods-style
/// floating proximity card that rises the moment a Moltis gateway is spotted
/// on the local network.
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
                    matchedSavedServer: ConnectURLHelper.matchingSavedServer(
                        for: server,
                        in: authManager.servers
                    ),
                    onSelectServer: { picked in
                        withAnimation(.snappy) {
                            proximitySelection.select(picked.id)
                        }
                    },
                    onReconnectSaved: { saved in
                        authManager.switchServer(saved)
                    },
                    onPairViaQR: {
                        withAnimation(.spring(duration: 0.35)) {
                            proximitySelection.dismissAll(in: bonjourBrowser.servers)
                        }
                        showingPairSheet = true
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
                savedServers: authManager.servers,
                onReconnectSaved: { saved in
                    authManager.switchServer(saved)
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
        }
        .onChange(of: bonjourBrowser.servers.map(\.id)) { _, _ in
            proximitySelection.reconcile(with: bonjourBrowser.servers)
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
                ? "1 Moltis nearby · Tap to view"
                : "\(count) Moltis nearby · Tap to view"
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
}
