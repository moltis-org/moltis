import SwiftUI

struct ConnectView: View {
    let reviewInvitation: (String) -> Void

    @Environment(\.openURL) private var openURL
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject private var cloudDeploy: CloudDeployModel
    @StateObject private var bonjourBrowser = BonjourBrowser()

    @State private var showingCloudDeploy = false
    @State private var serverURL = ""
    @State private var password = ""
    @State private var apiKey = ""
    @State private var authStatus: AuthStatusResponse?
    @State private var showError = false
    @State private var errorMessage = ""
    @State private var authMode: AuthMode = .check
    @State private var serverTrustStates: [String: ServerTrustState] = [:]
    @State private var serverPublicIdentity: [String: ServerPublicIdentity] = [:]

    enum AuthMode {
        case check
        case passkey
        case password
        case apiKey
    }

    enum ServerTrustState {
        case unknown
        case checking
        case trusted
        case needsCA
        case unavailable
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    ConnectWelcomeHero {
                        showingCloudDeploy = true
                    }
                }

                // Saved servers
                if !authManager.servers.isEmpty {
                    Section("Saved Servers") {
                        ServerListView()
                    }
                }

                Section("Pair via QR / Sheprd Relay") {
                    HStack(spacing: MoltisTokens.Space.lg) {
                        SettingsIcon(symbol: "qrcode.viewfinder", color: .teal)
                        Text("Scan the QR code on your Mac with Camera, or paste its pairing link here.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    PasteButton(payloadType: String.self) { values in
                        if let text = values.first { reviewInvitation(text) }
                    }
                }

                // Discovered via Bonjour/mDNS
                if !bonjourBrowser.servers.isEmpty {
                    Section("Nearby Servers") {
                        ForEach(bonjourBrowser.servers) { server in
                            VStack(alignment: .leading, spacing: 6) {
                                Button {
                                    selectDiscovered(server)
                                } label: {
                                    HStack {
                                        VStack(alignment: .leading) {
                                            HStack(spacing: 6) {
                                                if let emoji = discoveredDisplayEmoji(for: server) {
                                                    Text(emoji)
                                                }
                                                Text(discoveredDisplayName(for: server))
                                            }
                                            Text("\(server.host):\(server.port)")
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                        }
                                        Spacer()
                                        if let version = server.version {
                                            Text("v\(version)")
                                                .font(.caption2)
                                                .foregroundStyle(.tertiary)
                                        }
                                    }
                                }
                                .buttonStyle(.plain)

                                switch trustState(for: server) {
                                case .checking:
                                    HStack(spacing: 8) {
                                        ProgressView()
                                            .scaleEffect(0.8)
                                        Text("Checking certificate trust...")
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                    }
                                case .needsCA:
                                    if server.caCertURL != nil {
                                        Button {
                                            downloadCACertificate(for: server)
                                        } label: {
                                            Label("Download CA Certificate", systemImage: "arrow.down.doc.fill")
                                        }
                                        .buttonStyle(.borderedProminent)
                                        .controlSize(.small)
                                    }
                                case .trusted, .unknown, .unavailable:
                                    EmptyView()
                                }
                            }
                        }
                    }

                    if needsCertificateTrustHelp {
                        Section("Trust This Certificate (iOS)") {
                            Text("Only required when the app says Download CA Certificate.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            Button("Re-check Certificate Trust") {
                                Task { await refreshNearbyServerTrustStates(force: true) }
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)

                            Text("1. Tap Download CA Certificate for your server.")
                            Text("2. In Safari, allow the profile download.")
                            Text("3. Open Settings > General > VPN & Device Management, then install the downloaded profile.")
                            Text("4. Open Settings > General > About > Certificate Trust Settings.")
                            Text("5. Enable full trust for Moltis Local CA, then return and tap Check Connection.")
                        }
                    }
                }

                // New server
                Section {
                    TextField("Server URL", text: $serverURL)
                        .textContentType(.URL)
                        .keyboardType(.URL)
                        .autocapitalization(.none)
                        .disableAutocorrection(true)

                    switch authMode {
                    case .check:
                        Button {
                            Task { await checkServer() }
                        } label: {
                            Text("Check Connection")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .disabled(serverURL.isEmpty || authManager.isAuthenticating)

                    case .passkey:
                        Button {
                            Task { await loginWithPasskey() }
                        } label: {
                            Text("Sign In with Passkey")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .disabled(authManager.isAuthenticating)

                        if authStatus?.hasPassword == true {
                            Button("Use Password Instead") {
                                authMode = .password
                            }
                            .font(.caption)
                        }

                        Button("Use API Key Instead") {
                            authMode = .apiKey
                        }
                        .font(.caption)

                    case .password:
                        SecureField("Password", text: $password)
                            .textContentType(.password)

                        Button {
                            Task { await loginWithPassword() }
                        } label: {
                            Text("Connect")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .disabled(password.isEmpty || authManager.isAuthenticating)

                        if authStatus?.hasPasskeys == true {
                            Button("Use Passkey Instead") {
                                authMode = .passkey
                            }
                            .font(.caption)
                        }

                        Button("Use API Key Instead") {
                            authMode = .apiKey
                        }
                        .font(.caption)

                    case .apiKey:
                        TextField("API Key (mk_...)", text: $apiKey)
                            .autocapitalization(.none)
                            .disableAutocorrection(true)

                        Button {
                            Task { await connectWithApiKey() }
                        } label: {
                            Text("Connect with API Key")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .disabled(apiKey.isEmpty || authManager.isAuthenticating)

                        if authStatus?.hasPasskeys == true {
                            Button("Use Passkey Instead") {
                                authMode = .passkey
                            }
                            .font(.caption)
                        }

                        if authStatus?.hasPassword == true {
                            Button("Use Password Instead") {
                                authMode = .password
                            }
                            .font(.caption)
                        }

                        if authStatus?.hasPassword != true && authStatus?.hasPasskeys != true {
                            Text("Check Connection to detect available sign-in methods.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                } header: {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Connect to Server")
                            .textCase(nil)
                        if authMode == .check {
                            Text("Remote access needs auth configured (password or passkey) and GraphQL enabled.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .textCase(nil)
                        }
                    }
                }

                if authManager.isAuthenticating {
                    Section {
                        HStack {
                            ProgressView()
                            Text("Connecting...")
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .navigationTitle("Connect")
            .navigationBarTitleDisplayMode(.inline)
            .sheet(isPresented: $showingCloudDeploy) {
                CloudDeployView()
                    .environmentObject(cloudDeploy)
                    .environmentObject(authManager)
            }
            .onAppear {
                bonjourBrowser.start()
                Task {
                    await refreshNearbyServerTrustStates(force: true)
                    await refreshNearbyServerPublicIdentity(force: true)
                }
            }
            .onChange(of: bonjourBrowser.servers.map(\.id)) { _, _ in
                Task {
                    await refreshNearbyServerTrustStates(force: false)
                    await refreshNearbyServerPublicIdentity(force: false)
                }
            }
            .onDisappear { bonjourBrowser.stop() }
            .alert("Connection Error", isPresented: $showError) {
                Button("OK") {}
            } message: {
                Text(errorMessage)
            }
        }
    }
}

extension ConnectView {
    private func selectDiscovered(_ server: DiscoveredServer) {
        if let discoveredURL = server.url {
            serverURL = discoveredURL.absoluteString
        } else {
            serverURL = "https://\(server.host):\(server.port)"
        }
        authMode = .check
        Task { await checkServer() }
    }

    private func checkServer() async {
        guard let url = URL(string: normalizeURL(serverURL)) else {
            showError(message: "Invalid URL")
            return
        }

        do {
            authStatus = try await authManager.checkStatus(url: url)
            if let status = authStatus {
                let graphQLEnabled: Bool?
                if let statusGraphQLEnabled = status.graphqlEnabled {
                    graphQLEnabled = statusGraphQLEnabled
                } else {
                    graphQLEnabled = await authManager.checkGraphQLEnabled(url: url)
                }
                if graphQLEnabled == false {
                    showError(
                        message: "Enable GraphQL in Moltis (Settings > GraphQL), then check the connection again."
                    )
                } else if status.setupRequired || !status.setupComplete {
                    showError(
                        message: "Set up a password or passkey on the Moltis host, then try again from iOS."
                    )
                } else if status.authDisabled {
                    // No auth needed — connect directly with empty key
                    await connectWithApiKey()
                } else if status.hasPasskeys {
                    authMode = .passkey
                } else if status.hasPassword {
                    authMode = .password
                } else {
                    showError(message: "Server requires authentication but no password or passkey is configured.")
                }
            }
        } catch {
            if isCertificateTrustError(error) {
                showError(message: "TLS certificate is not trusted yet. Download and trust the Moltis Local CA for this server.")
                await refreshNearbyServerTrustStates(force: true)
                return
            }
            showError(message: error.localizedDescription)
        }
    }

    private func loginWithPasskey() async {
        guard let url = URL(string: normalizeURL(serverURL)) else {
            showError(message: "Invalid URL")
            return
        }
        let identity = await authManager.fetchPublicIdentity(url: url)
        let name = identity?.normalizedName ?? url.host ?? "Server"

        do {
            _ = try await authManager.loginWithPasskeyAndCreateApiKey(
                serverURL: url,
                serverName: name
            )
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
        } catch {
            if let message = passkeyDomainAssociationErrorMessage(error, serverURL: url) {
                if authStatus?.hasPassword == true {
                    authMode = .password
                }
                showError(message: message)
                return
            }
            showError(message: error.localizedDescription)
        }
    }

    private func loginWithPassword() async {
        guard let url = URL(string: normalizeURL(serverURL)) else {
            showError(message: "Invalid URL")
            return
        }
        let identity = await authManager.fetchPublicIdentity(url: url)
        let name = identity?.normalizedName ?? url.host ?? "Server"

        do {
            _ = try await authManager.loginAndCreateApiKey(
                serverURL: url, password: password, serverName: name
            )
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
        } catch {
            showError(message: error.localizedDescription)
        }
    }

    private func connectWithApiKey() async {
        guard let url = URL(string: normalizeURL(serverURL)) else {
            showError(message: "Invalid URL")
            return
        }
        let identity = await authManager.fetchPublicIdentity(url: url)
        let name = identity?.normalizedName ?? url.host ?? "Server"

        do {
            _ = try await authManager.connectWithApiKey(
                serverURL: url, apiKey: apiKey, serverName: name
            )
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
        } catch {
            showError(message: error.localizedDescription)
        }
    }

    private func showError(message: String) {
        errorMessage = message
        showError = true
    }

    private func normalizeURL(_ input: String) -> String {
        var url = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if !url.hasPrefix("http://") && !url.hasPrefix("https://") {
            url = "https://\(url)"
        }
        return url
    }

    private func passkeyDomainAssociationErrorMessage(_ error: Error, serverURL: URL) -> String? {
        let description = (error as NSError).localizedDescription.lowercased()
        guard description.contains("not associated with domain") else {
            return nil
        }

        let host = serverURL.host ?? "this server"
        return "Passkey sign-in is not available for \(host) in this iOS app. Use Password instead."
    }

    private var needsCertificateTrustHelp: Bool {
        bonjourBrowser.servers.contains { trustState(for: $0) == .needsCA }
    }

    private func trustState(for server: DiscoveredServer) -> ServerTrustState {
        serverTrustStates[server.id] ?? .unknown
    }

    private func discoveredPublicIdentity(for server: DiscoveredServer) -> ServerPublicIdentity? {
        serverPublicIdentity[server.id]
    }

    private func discoveredDisplayName(for server: DiscoveredServer) -> String {
        discoveredPublicIdentity(for: server)?.normalizedName ?? server.name
    }

    private func discoveredDisplayEmoji(for server: DiscoveredServer) -> String? {
        discoveredPublicIdentity(for: server)?.normalizedEmoji
    }

    private func downloadCACertificate(for server: DiscoveredServer) {
        guard let caCertURL = server.caCertURL else { return }
        openURL(caCertURL)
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
            if response is HTTPURLResponse {
                return .trusted
            }
            return .unavailable
        } catch {
            if isCertificateTrustError(error) {
                return .needsCA
            }
            return .unavailable
        }
    }

    private func isCertificateTrustError(_ error: Error) -> Bool {
        let nsError = error as NSError
        guard nsError.domain == NSURLErrorDomain else { return false }
        return [
            NSURLErrorServerCertificateHasBadDate,
            NSURLErrorServerCertificateUntrusted,
            NSURLErrorServerCertificateHasUnknownRoot,
            NSURLErrorServerCertificateNotYetValid,
            NSURLErrorSecureConnectionFailed,
        ].contains(nsError.code)
    }
}
