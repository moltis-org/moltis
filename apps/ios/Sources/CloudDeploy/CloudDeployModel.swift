import AuthenticationServices
import Foundation
import UIKit

/// Coordinates DigitalOcean OAuth (RFC 7591 + PKCE) or API-token authentication,
/// live droplet catalog loading, background-protected provisioning, zero-touch
/// Moltis pairing into `AuthManager`, and droplet management.
@MainActor
final class CloudDeployModel: ObservableObject {
    static let tokenKeychainKey = "digitalocean.api.token"
    static let pendingDeployKeychainKey = "digitalocean.pending.deployment"

    @Published var token = ""
    @Published var storedAuth: DigitalOceanStoredAuth?
    @Published var pendingDeployments: [PendingCloudDeployment] = []
    @Published var signingIn = false
    @Published var loadingCatalog = false
    @Published var catalog = DigitalOceanCatalog()

    @Published var selectedSizeSlug = DropletPreset.standard.slug
    @Published var region = "nyc3"
    @Published var serverName = MoltisCloudInit.defaultServerName(region: "nyc3")
    @Published var customDomain = ""
    @Published var prepullSandboxImage = true
    @Published var enableHeadlessBrowser = false

    @Published var activeStep: CloudDeployStep?
    @Published var elapsedSeconds = 0
    @Published var deployingName: String?
    @Published var completedServer: ServerConnection? {
        didSet { onboardingServer = completedServer }
    }
    // Back dismisses the wizard without losing the paired server or its setup button.
    @Published var onboardingServer: ServerConnection?
    @Published var completedServerName: String?
    @Published var completedServerURL: String?
    /// Ephemeral random admin password returned once during bootstrap (memory-only, never persisted).
    @Published var completedBootstrapPassword: String?
    @Published var accountErrorMessage: String?
    @Published var deployErrorMessage: String?
    @Published var destroyingIDs: Set<Int> = []

    var deployTask: Task<Void, Never>?
    var deployGeneration: UInt64 = 0
    var accountGeneration: UInt64 = 0
    var timerTask: Task<Void, Never>?
    var backgroundTaskID: UIBackgroundTaskIdentifier = .invalid
    var authAnchor: CloudWebAuthAnchor?
    var authSession: ASWebAuthenticationSession?
    let client = DigitalOceanClient()
    let oauth = DigitalOceanOAuth()
    let liveActivity = LiveActivityManager()

    var isDeploying: Bool { activeStep != nil }
    var tokenSaved: Bool { storedAuth != nil }
    var isSignedInWithOAuth: Bool { storedAuth?.isOAuth == true }
    var hasAccount: Bool {
        storedAuth != nil || !token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var availableSizes: [DropletSize] {
        let live = DropletSizing.sizes(in: region, from: catalog.sizes)
        return live.isEmpty ? DropletPreset.allCases.map(\.fallbackSize) : live
    }

    var selectedSize: DropletSize? {
        availableSizes.first(where: { $0.slug == selectedSizeSlug })
    }

    var regionName: String {
        catalog.regions.first(where: { $0.slug == region })?.name ?? region
    }

    var canDeploy: Bool { tokenSaved && !isDeploying && !signingIn }

    func price(of size: DropletSize) -> String {
        catalog.sizes.isEmpty ? "~\(size.monthlyPrice)" : size.monthlyPrice
    }

    func hourlyPrice(of size: DropletSize) -> String {
        catalog.sizes.isEmpty ? "~\(size.hourlyPrice)" : size.hourlyPrice
    }

    func loadSavedTokenAndCatalog() async {
        loadPendingDeployments()
        guard !isDeploying else { return }
        if storedAuth != nil {
            if catalog.sizes.isEmpty, !loadingCatalog {
                await refreshCatalog()
            }
            return
        }
        if let saved = KeychainHelper.loadString(key: Self.tokenKeychainKey),
           let auth = DigitalOceanStoredAuth.decodeStored(saved) {
            storedAuth = auth
            if !auth.isOAuth {
                token = auth.bearer
            }
            await refreshCatalog()
        }
    }

    /// Launches in-app DigitalOcean OAuth 2.0 PKCE sign-in via `ASWebAuthenticationSession`.
    func signInWithDigitalOcean() async {
        guard !signingIn, !isDeploying else { return }
        accountGeneration &+= 1
        let gen = accountGeneration
        signingIn = true
        accountErrorMessage = nil

        do {
            let authRequest = try await oauth.beginAuthorization()
            guard accountGeneration == gen else { return }
            let callbackURL = try await runWebAuthSession(url: authRequest.authorizeURL)
            guard accountGeneration == gen else { return }
            let code = try DigitalOceanOAuth.parseCallback(url: callbackURL, expectedState: authRequest.state)
            let tokens = try await oauth.exchangeCode(request: authRequest, code: code)
            guard accountGeneration == gen else { return }
            let auth = DigitalOceanStoredAuth.oauth(tokens)
            persistAuth(auth)
            storedAuth = auth
            token = ""
            deployErrorMessage = nil
            loadingCatalog = true
            let loaded = try await client.fetchCatalog(token: tokens.accessToken)
            guard accountGeneration == gen else { return }
            applyCatalog(loaded)
        } catch let err as ASWebAuthenticationSessionError where err.code == .canceledLogin {
            // User dismissed the in-app auth sheet.
        } catch is CancellationError {
            // Account state changed while sign-in was in flight.
        } catch {
            if accountGeneration == gen {
                accountErrorMessage = error.localizedDescription
            }
        }
        if accountGeneration == gen {
            loadingCatalog = false
            signingIn = false
            authAnchor = nil
            authSession = nil
        }
    }

    func cancelSignIn() {
        guard signingIn else { return }
        accountGeneration &+= 1
        authSession?.cancel()
        authSession = nil
        signingIn = false
        loadingCatalog = false
        authAnchor = nil
    }

    func saveTokenAndRefresh() async {
        accountGeneration &+= 1
        let gen = accountGeneration
        signingIn = false
        authSession?.cancel()
        authSession = nil
        authAnchor = nil
        accountErrorMessage = nil

        do {
            let cleaned = try DigitalOceanClient.cleanToken(token)
            token = cleaned
            loadingCatalog = true
            let loaded = try await client.fetchCatalog(token: cleaned)
            guard accountGeneration == gen else { return }
            let auth = DigitalOceanStoredAuth.personalToken(cleaned)
            persistAuth(auth)
            storedAuth = auth
            deployErrorMessage = nil
            applyCatalog(loaded)
        } catch is CancellationError {
            // Account changed while request was in flight.
        } catch {
            if accountGeneration == gen {
                accountErrorMessage = error.localizedDescription
            }
        }
        if accountGeneration == gen {
            loadingCatalog = false
        }
    }

    func refreshCatalog() async {
        guard hasAccount else { return }
        let gen = accountGeneration
        loadingCatalog = true
        accountErrorMessage = nil
        do {
            let bearer = try await resolveBearerToken(expectedGeneration: gen)
            let loaded = try await client.fetchCatalog(token: bearer)
            guard accountGeneration == gen else { return }
            applyCatalog(loaded)
        } catch is CancellationError {
            // Signed out or switched accounts while refreshing.
        } catch {
            if accountGeneration == gen {
                accountErrorMessage = error.localizedDescription
            }
        }
        if accountGeneration == gen {
            loadingCatalog = false
        }
    }

    func forgetToken() {
        accountGeneration &+= 1
        let oldAuth = storedAuth
        KeychainHelper.delete(key: Self.tokenKeychainKey)
        clearAllPendingDeployments()
        storedAuth = nil
        token = ""
        loadingCatalog = false
        signingIn = false
        authSession?.cancel()
        authSession = nil
        authAnchor = nil
        catalog = DigitalOceanCatalog()
        completedServer = nil
        completedServerName = nil
        completedServerURL = nil
        completedBootstrapPassword = nil
        accountErrorMessage = nil
        deployErrorMessage = nil
        if case let .oauth(tokens) = oldAuth {
            let oauthClient = oauth
            Task { await oauthClient.revoke(token: tokens.accessToken) }
        }
    }

    func selectSize(_ slug: String) {
        selectedSizeSlug = slug
    }

    func selectRegion(_ newRegion: String) {
        region = newRegion
        if let resolved = DropletSizing.resolve(desiredSlug: selectedSizeSlug, in: newRegion, from: catalog.sizes) {
            selectedSizeSlug = resolved
        }
        serverName = MoltisCloudInit.defaultServerName(region: newRegion)
    }

    func cancelDeploy() {
        deployGeneration &+= 1
        deployTask?.cancel()
        deployTask = nil
        liveActivity.dismiss()
        clearDeployUI()
    }

    func clearBootstrapPassword() {
        completedBootstrapPassword = nil
    }

    func startAnother() {
        completedServer = nil
        completedServerName = nil
        completedServerURL = nil
        completedBootstrapPassword = nil
    }
}
