import SwiftUI

/// Dedicated sheet for manually connecting to a remote Moltis gateway by URL
/// using Passkey, Password, or API Key authentication.
struct ManualServerSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var authManager: AuthManager

    @State private var serverURL = ""
    @State private var password = ""
    @State private var apiKey = ""
    @State private var authStatus: AuthStatusResponse?
    @State private var authMode: AuthMode = .check
    @State private var showError = false
    @State private var errorMessage = ""
    @State private var authTask: Task<Void, Never>?

    enum AuthMode {
        case check
        case passkey
        case password
        case apiKey
        case confirmNoAuth
    }

    private var isWorking: Bool {
        authTask != nil || authManager.isAuthenticating
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("https://moltis.example.com", text: $serverURL)
                        .textContentType(.URL)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .disabled(isWorking)
                        .onChange(of: serverURL) { _, _ in
                            cancelInFlightTask()
                            if authMode != .check {
                                authMode = .check
                                authStatus = nil
                            }
                        }

                    authControls
                } header: {
                    Text("Gateway Address")
                } footer: {
                    if authMode == .check {
                        Text("Remote access requires authentication (password or passkey) and GraphQL enabled.")
                    }
                }

                if isWorking {
                    Section {
                        HStack(spacing: MoltisTokens.Space.md) {
                            ProgressView()
                            Text("Connecting…")
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .navigationTitle("Connect by URL")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        cancelInFlightTask()
                        dismiss()
                    }
                }
            }
            .onDisappear {
                cancelInFlightTask()
            }
            .alert("Connection Error", isPresented: $showError) {
                Button("OK") {}
            } message: {
                Text(errorMessage)
            }
        }
    }

    @ViewBuilder
    private var authControls: some View {
        switch authMode {
        case .check:
            Button {
                startTask { await checkServer() }
            } label: {
                Text("Check Connection")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(serverURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isWorking)

        case .passkey:
            Button {
                startTask { await loginWithPasskey() }
            } label: {
                Text("Sign In with Passkey")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(isWorking)

            if authStatus?.hasPassword == true {
                Button("Use Password Instead") { authMode = .password }
                    .font(.caption)
                    .disabled(isWorking)
            }
            Button("Use API Key Instead") { authMode = .apiKey }
                .font(.caption)
                .disabled(isWorking)

        case .password:
            SecureField("Password", text: $password)
                .textContentType(.password)
                .disabled(isWorking)

            Button {
                startTask { await loginWithPassword() }
            } label: {
                Text("Connect")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(password.isEmpty || isWorking)

            if authStatus?.hasPasskeys == true {
                Button("Use Passkey Instead") { authMode = .passkey }
                    .font(.caption)
                    .disabled(isWorking)
            }
            Button("Use API Key Instead") { authMode = .apiKey }
                .font(.caption)
                .disabled(isWorking)

        case .apiKey:
            TextField("API Key (mk_...)", text: $apiKey)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .disabled(isWorking)

            Button {
                startTask { await connectWithApiKey() }
            } label: {
                Text("Connect with API Key")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(apiKey.isEmpty || isWorking)

            if authStatus?.hasPasskeys == true {
                Button("Use Passkey Instead") { authMode = .passkey }
                    .font(.caption)
                    .disabled(isWorking)
            }
            if authStatus?.hasPassword == true {
                Button("Use Password Instead") { authMode = .password }
                    .font(.caption)
                    .disabled(isWorking)
            }

        case .confirmNoAuth:
            Text("This server reports authentication is disabled. Only continue if you trust this host.")
                .font(.footnote)
                .foregroundStyle(.secondary)

            Button {
                startTask { await connectWithApiKey() }
            } label: {
                Text("Connect Without Auth")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(isWorking)
        }
    }
}

extension ManualServerSheet {
    private func startTask(_ operation: @escaping @MainActor () async -> Void) {
        cancelInFlightTask()
        authTask = Task {
            defer { authTask = nil }
            await operation()
        }
    }

    private func cancelInFlightTask() {
        authTask?.cancel()
        authTask = nil
    }

    private func checkServer() async {
        guard let url = URL(string: ConnectURLHelper.normalizeURL(serverURL)) else {
            presentError("Invalid URL")
            return
        }

        do {
            let status = try await authManager.checkStatus(url: url)
            guard !Task.isCancelled else { return }
            authStatus = status
            let graphQLEnabled: Bool?
            if let statusGraphQLEnabled = status.graphqlEnabled {
                graphQLEnabled = statusGraphQLEnabled
            } else {
                graphQLEnabled = await authManager.checkGraphQLEnabled(url: url)
            }
            guard !Task.isCancelled else { return }
            applyCheckResult(status: status, graphQLEnabled: graphQLEnabled)
        } catch {
            guard !Task.isCancelled else { return }
            if ConnectURLHelper.isCertificateTrustError(error) {
                presentError(
                    "TLS certificate is not trusted for this server. "
                        + "Pair via QR code or use a trusted HTTPS endpoint."
                )
                return
            }
            presentError(error.localizedDescription)
        }
    }

    private func applyCheckResult(status: AuthStatusResponse, graphQLEnabled: Bool?) {
        if graphQLEnabled == false {
            presentError("Enable GraphQL in Moltis (Settings > GraphQL), then check the connection again.")
        } else if status.setupRequired || !status.setupComplete {
            presentError("Set up a password or passkey on the Moltis host, then try again from iOS.")
        } else if status.authDisabled {
            authMode = .confirmNoAuth
        } else if status.hasPasskeys {
            authMode = .passkey
        } else if status.hasPassword {
            authMode = .password
        } else {
            presentError("Server requires authentication but no password or passkey is configured.")
        }
    }

    private func loginWithPasskey() async {
        guard let url = URL(string: ConnectURLHelper.normalizeURL(serverURL)) else {
            presentError("Invalid URL")
            return
        }
        let identity = await authManager.fetchPublicIdentity(url: url)
        guard !Task.isCancelled else { return }
        let name = identity?.normalizedName ?? url.host ?? "Server"

        do {
            _ = try await authManager.loginWithPasskeyAndCreateApiKey(
                serverURL: url,
                serverName: name
            )
            guard !Task.isCancelled else { return }
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
            dismiss()
        } catch {
            guard !Task.isCancelled else { return }
            if let message = ConnectURLHelper.passkeyDomainAssociationErrorMessage(error, serverURL: url) {
                if authStatus?.hasPassword == true {
                    authMode = .password
                }
                presentError(message)
                return
            }
            presentError(error.localizedDescription)
        }
    }

    private func loginWithPassword() async {
        guard let url = URL(string: ConnectURLHelper.normalizeURL(serverURL)) else {
            presentError("Invalid URL")
            return
        }
        let identity = await authManager.fetchPublicIdentity(url: url)
        guard !Task.isCancelled else { return }
        let name = identity?.normalizedName ?? url.host ?? "Server"

        do {
            _ = try await authManager.loginAndCreateApiKey(
                serverURL: url,
                password: password,
                serverName: name
            )
            guard !Task.isCancelled else { return }
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
            dismiss()
        } catch {
            guard !Task.isCancelled else { return }
            presentError(error.localizedDescription)
        }
    }

    private func connectWithApiKey() async {
        guard let url = URL(string: ConnectURLHelper.normalizeURL(serverURL)) else {
            presentError("Invalid URL")
            return
        }
        let identity = await authManager.fetchPublicIdentity(url: url)
        guard !Task.isCancelled else { return }
        let name = identity?.normalizedName ?? url.host ?? "Server"

        do {
            _ = try await authManager.connectWithApiKey(
                serverURL: url,
                apiKey: apiKey,
                serverName: name
            )
            guard !Task.isCancelled else { return }
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
            dismiss()
        } catch {
            guard !Task.isCancelled else { return }
            presentError(error.localizedDescription)
        }
    }

    private func presentError(_ message: String) {
        errorMessage = message
        showError = true
    }
}
