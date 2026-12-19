import SwiftUI

extension NearbyProximityCard {
    @ViewBuilder
    var actionArea: some View {
        switch step {
        case .idle:
            if effectiveNeedsCA, let caCertURL = activeServer.caCertURL {
                caTrustButtons(caCertURL: caCertURL)
            } else {
                idleActions
            }
        case .checking:
            ProgressView("Connecting…")
                .padding(.vertical, MoltisTokens.Space.lg)
        case .needsCA:
            if let caCertURL = activeServer.caCertURL {
                caTrustButtons(caCertURL: caCertURL)
            } else {
                retryButton
            }
        case .passkey:
            passkeyActions
        case .password:
            passwordActions
        case .apiKey:
            apiKeyActions
        case .failed:
            retryButton
        }
    }

    private var idleActions: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            Button {
                Task { await checkAndConnect() }
            } label: {
                Text("Connect")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .accessibilityIdentifier("nearby-connect-button")

            Button("Not now", action: onDismiss)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .padding(.top, 2)
        }
    }

    private var passkeyActions: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            Button {
                Task { await loginWithPasskey() }
            } label: {
                Label("Sign In with Passkey", systemImage: "person.badge.key.fill")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(authManager.isAuthenticating)

            HStack(spacing: MoltisTokens.Space.xl) {
                if authStatus?.hasPassword == true {
                    Button("Use Password") { step = .password }
                }
                Button("Use API Key") { step = .apiKey }
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
    }

    private var passwordActions: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            SecureField("Password", text: $password)
                .textContentType(.password)
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .background(Color(uiColor: .tertiarySystemBackground), in: RoundedRectangle(cornerRadius: 12))

            Button {
                Task { await loginWithPassword() }
            } label: {
                Text("Connect")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(password.isEmpty || authManager.isAuthenticating)

            HStack(spacing: MoltisTokens.Space.xl) {
                if authStatus?.hasPasskeys == true {
                    Button("Use Passkey") { step = .passkey }
                }
                Button("Use API Key") { step = .apiKey }
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
    }

    private var apiKeyActions: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            TextField("API Key (mk_...)", text: $apiKey)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .background(Color(uiColor: .tertiarySystemBackground), in: RoundedRectangle(cornerRadius: 12))

            Button {
                Task { await connectWithApiKey() }
            } label: {
                Text("Connect with API Key")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)
            .disabled(apiKey.isEmpty || authManager.isAuthenticating)

            HStack(spacing: MoltisTokens.Space.xl) {
                if authStatus?.hasPasskeys == true {
                    Button("Use Passkey") { step = .passkey }
                }
                if authStatus?.hasPassword == true {
                    Button("Use Password") { step = .password }
                }
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
    }

    private func caTrustButtons(caCertURL: URL) -> some View {
        VStack(spacing: MoltisTokens.Space.md) {
            Button {
                openURL(caCertURL)
                showCASteps = true
            } label: {
                Label("Download CA Certificate", systemImage: "arrow.down.doc.fill")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)

            if showCASteps {
                VStack(alignment: .leading, spacing: 4) {
                    Text("1. Allow the profile download in Safari.")
                    Text("2. Settings > General > VPN & Device Management > Install.")
                    Text("3. Settings > General > About > Certificate Trust Settings > Enable Moltis Local CA.")
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
                .background(Color(uiColor: .tertiarySystemBackground), in: RoundedRectangle(cornerRadius: 12))
            }

            HStack(spacing: MoltisTokens.Space.lg) {
                Button("Re-check Trust") {
                    Task {
                        await onRefreshTrust()
                        await checkAndConnect()
                    }
                }
                .moltisButtonKind(.secondary)
                .controlSize(.regular)

                Button("Not now", action: onDismiss)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var retryButton: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            Button {
                Task { await checkAndConnect() }
            } label: {
                Text("Try Again")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accentSolid)
            .controlSize(.large)

            Button("Not now", action: onDismiss)
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
    }

    func resetFlow() {
        step = .idle
        authStatus = nil
        password = ""
        apiKey = ""
        showCASteps = false
    }

    func checkAndConnect() async {
        guard let url = activeServer.url else {
            step = .failed("Invalid server address.")
            return
        }
        step = .checking
        do {
            let status = try await authManager.checkStatus(url: url)
            authStatus = status

            let graphQLEnabled: Bool?
            if let statusGraphQLEnabled = status.graphqlEnabled {
                graphQLEnabled = statusGraphQLEnabled
            } else {
                graphQLEnabled = await authManager.checkGraphQLEnabled(url: url)
            }

            if graphQLEnabled == false {
                step = .failed("Enable GraphQL in Moltis (Settings > GraphQL), then try again.")
            } else if status.setupRequired || !status.setupComplete {
                step = .failed("Set up a password or passkey on the Moltis host first, then try again.")
            } else if status.authDisabled {
                await connectWithApiKey()
            } else if status.hasPasskeys {
                step = .passkey
            } else if status.hasPassword {
                step = .password
            } else {
                step = .failed("Server requires authentication, but no password or passkey is configured.")
            }
        } catch {
            if ConnectURLHelper.isCertificateTrustError(error) {
                step = .needsCA
                await onRefreshTrust()
                return
            }
            step = .failed(error.localizedDescription)
        }
    }

    private func loginWithPasskey() async {
        guard let url = activeServer.url else { return }
        step = .checking
        let identity = await authManager.fetchPublicIdentity(url: url)
        let name = identity?.normalizedName ?? displayName

        do {
            _ = try await authManager.loginWithPasskeyAndCreateApiKey(
                serverURL: url,
                serverName: name
            )
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
        } catch {
            if let message = ConnectURLHelper.passkeyDomainAssociationErrorMessage(error, serverURL: url) {
                if authStatus?.hasPassword == true {
                    step = .password
                } else {
                    step = .failed(message)
                }
                return
            }
            step = .failed(error.localizedDescription)
        }
    }

    private func loginWithPassword() async {
        guard let url = activeServer.url else { return }
        step = .checking
        let identity = await authManager.fetchPublicIdentity(url: url)
        let name = identity?.normalizedName ?? displayName

        do {
            _ = try await authManager.loginAndCreateApiKey(
                serverURL: url,
                password: password,
                serverName: name
            )
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
        } catch {
            step = .failed(error.localizedDescription)
        }
    }

    private func connectWithApiKey() async {
        guard let url = activeServer.url else { return }
        step = .checking
        let identity = await authManager.fetchPublicIdentity(url: url)
        let name = identity?.normalizedName ?? displayName

        do {
            _ = try await authManager.connectWithApiKey(
                serverURL: url,
                apiKey: apiKey,
                serverName: name
            )
            authManager.updateServerEmoji(identity?.normalizedEmoji, forURL: url)
        } catch {
            step = .failed(error.localizedDescription)
        }
    }
}
