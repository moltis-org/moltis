import AuthenticationServices
import Foundation
import UIKit

extension CloudDeployModel {
    func deploy(into authManager: AuthManager) {
        guard !isDeploying, tokenSaved else { return }
        let snapshot = makeDeploySnapshot()
        deployGeneration &+= 1
        let gen = deployGeneration
        accountErrorMessage = nil
        deployErrorMessage = nil
        completedServer = nil
        completedServerName = nil
        completedServerURL = nil
        deployingName = snapshot.fallbackName
        activeStep = .creatingDroplet
        elapsedSeconds = 0
        startElapsedTimer(for: gen)
        beginDeployBackgroundTask()
        liveActivity.startActivity(initialStep: .deploying)

        let accountGen = accountGeneration
        deployTask = Task { [weak self] in
            await self?.runDeployPipeline(
                snapshot: snapshot,
                generation: gen,
                accountGeneration: accountGen,
                authManager: authManager
            )
        }
    }

    func destroyDroplet(_ droplet: DropletSummary) async {
        guard !destroyingIDs.contains(droplet.id) else { return }
        let gen = accountGeneration
        destroyingIDs.insert(droplet.id)
        deployErrorMessage = nil
        do {
            let bearer = try await resolveBearerToken(expectedGeneration: gen)
            try await client.destroyDroplet(token: bearer, id: droplet.id)
            if accountGeneration == gen {
                catalog.droplets.removeAll { $0.id == droplet.id }
                if pendingDeployment?.dropletID == droplet.id {
                    clearPendingDeployment()
                }
            }
        } catch is CancellationError {
            // Account changed while destroying.
        } catch {
            if accountGeneration == gen {
                deployErrorMessage = error.localizedDescription
            }
        }
        destroyingIDs.remove(droplet.id)
    }

    func persistAuth(_ auth: DigitalOceanStoredAuth) {
        if let encoded = auth.encodeStored(), let data = encoded.data(using: .utf8) {
            _ = KeychainHelper.save(key: Self.tokenKeychainKey, data: data, deviceOnly: true)
        }
    }

    func resolveBearerToken(expectedGeneration: UInt64) async throws -> String {
        guard accountGeneration == expectedGeneration else { throw CancellationError() }
        if let current = storedAuth {
            switch current {
            case let .personalToken(pat):
                return try DigitalOceanClient.cleanToken(pat)
            case let .oauth(tokens):
                if tokens.isExpiring(), let refresh = tokens.refreshToken {
                    let refreshed = try await oauth.refresh(clientID: tokens.clientID, refreshToken: refresh)
                    guard accountGeneration == expectedGeneration else { throw CancellationError() }
                    let updated = DigitalOceanStoredAuth.oauth(refreshed)
                    persistAuth(updated)
                    storedAuth = updated
                    return refreshed.accessToken
                }
                return tokens.accessToken
            }
        }
        let cleaned = try DigitalOceanClient.cleanToken(token)
        guard accountGeneration == expectedGeneration else { throw CancellationError() }
        let auth = DigitalOceanStoredAuth.personalToken(cleaned)
        persistAuth(auth)
        storedAuth = auth
        return cleaned
    }

    func runWebAuthSession(url: URL) async throws -> URL {
        let anchor = CloudWebAuthAnchor()
        authAnchor = anchor
        return try await withCheckedThrowingContinuation { continuation in
            let session = ASWebAuthenticationSession(
                url: url,
                callback: .customScheme(DigitalOceanOAuth.mobileCallbackScheme)
            ) { callbackURL, error in
                if let error {
                    continuation.resume(throwing: error)
                } else if let callbackURL {
                    continuation.resume(returning: callbackURL)
                } else {
                    continuation.resume(
                        throwing: DigitalOceanOAuthError.invalidResponse("Sign-in did not complete.")
                    )
                }
            }
            session.presentationContextProvider = anchor
            session.prefersEphemeralWebBrowserSession = false
            authSession = session
            if !session.start() {
                continuation.resume(
                    throwing: DigitalOceanOAuthError.invalidResponse("Could not start DigitalOcean sign-in sheet.")
                )
            }
        }
    }

    func applyCatalog(_ loaded: DigitalOceanCatalog) {
        catalog = loaded
        if !loaded.regions.contains(where: { $0.slug == region }), let first = loaded.regions.first {
            region = first.slug
        }
        if let resolved = DropletSizing.resolve(desiredSlug: selectedSizeSlug, in: region, from: loaded.sizes) {
            selectedSizeSlug = resolved
        }
    }

    func clearDeployUI() {
        timerTask?.cancel()
        timerTask = nil
        activeStep = nil
        deployingName = nil
        endDeployBackgroundTask()
    }
}

// MARK: - Pipeline Helpers

extension CloudDeployModel {
    struct ProvisionedDroplet {
        let droplet: DropletSummary
        let bootstrapSecret: String
        let resolvedDomain: String?
    }

    static func isCancellationError(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        let nsError = error as NSError
        if nsError.domain == NSURLErrorDomain, nsError.code == NSURLErrorCancelled { return true }
        return Task.isCancelled
    }
}

private extension CloudDeployModel {
    struct DeploySnapshot {
        let region: String
        let sizeSlug: String
        let fallbackName: String
        let customDomain: String
        let prepullSandboxImage: Bool
        let enableHeadlessBrowser: Bool
        let sshKeys: [Int]
        let liveSizes: [DropletSize]
        let deviceName: String
    }

    func makeDeploySnapshot() -> DeploySnapshot {
        let trimmedName = serverName.trimmingCharacters(in: .whitespacesAndNewlines)
        let fallback = trimmedName.isEmpty ? MoltisCloudInit.defaultServerName(region: region) : trimmedName
        return DeploySnapshot(
            region: region,
            sizeSlug: selectedSizeSlug,
            fallbackName: fallback,
            customDomain: customDomain.trimmingCharacters(in: .whitespacesAndNewlines),
            prepullSandboxImage: prepullSandboxImage,
            enableHeadlessBrowser: enableHeadlessBrowser,
            sshKeys: catalog.sshKeys.map(\.id),
            liveSizes: catalog.sizes,
            deviceName: UIDevice.current.name
        )
    }

    func runDeployPipeline(
        snapshot: DeploySnapshot,
        generation: UInt64,
        accountGeneration: UInt64,
        authManager: AuthManager
    ) async {
        var createdDroplet: DropletSummary?
        var bearerForCleanup: String?
        do {
            let cleanedToken = try await resolveBearerToken(expectedGeneration: accountGeneration)
            bearerForCleanup = cleanedToken
            let provisioned = try await provisionDroplet(
                snapshot: snapshot,
                token: cleanedToken,
                generation: generation,
                onCreated: { createdDroplet = $0 }
            )
            createdDroplet = provisioned.droplet
            let (active, info) = try await waitAndBootstrapDroplet(
                provisioned: provisioned, token: cleanedToken, generation: generation
            )
            createdDroplet = active
            try completeDeployment(
                info: info, droplet: active, region: snapshot.region, generation: generation, authManager: authManager
            )
        } catch {
            if Self.isCancellationError(error) {
                cleanupCancelledDroplet(createdDroplet, bearer: bearerForCleanup)
                if createdDroplet == nil { clearPendingDeployment() }
                finishDeploy(for: generation)
            } else if deployGeneration == generation {
                deployErrorMessage = error.localizedDescription
                liveActivity.endActivity(success: false)
                finishDeploy(for: generation)
            }
        }
    }

    func provisionDroplet(
        snapshot: DeploySnapshot,
        token: String,
        generation: UInt64,
        onCreated: (DropletSummary) -> Void
    ) async throws -> ProvisionedDroplet {
        let resolvedName = try MoltisCloudInit.normalizeServerName(snapshot.fallbackName)
        if deployGeneration == generation { deployingName = resolvedName }
        let resolvedDomain = try MoltisCloudInit.normalizeDomain(
            snapshot.customDomain.isEmpty ? nil : snapshot.customDomain
        )
        guard let resolvedSize = DropletSizing.resolve(
            desiredSlug: snapshot.sizeSlug,
            in: snapshot.region,
            from: snapshot.liveSizes
        ) else {
            throw DigitalOceanClient.Failure.api(
                status: 422,
                message: "Selected size is unavailable in \(snapshot.region)."
            )
        }

        let bootstrapSecret = MoltisCloudInit.randomSecret()
        let userData = try MoltisCloudInit.render(MoltisCloudInit.Params(
            serverName: resolvedName,
            customDomain: resolvedDomain,
            bootstrapSecret: bootstrapSecret,
            deviceName: snapshot.deviceName,
            prepullSandboxImage: snapshot.prepullSandboxImage,
            enableHeadlessBrowser: snapshot.enableHeadlessBrowser
        ))

        try Task.checkCancellation()
        let created = try await client.createDroplet(
            token: token,
            request: CreateDropletRequest(
                name: resolvedName, region: snapshot.region, size: resolvedSize,
                sshKeys: snapshot.sshKeys, userData: userData
            )
        )
        onCreated(created)
        upsertDroplet(created)
        savePendingDeployment(PendingCloudDeployment(
            dropletID: created.id,
            serverName: created.name,
            region: snapshot.region,
            customDomain: resolvedDomain,
            publicIP: created.ipv4,
            bootstrapSecret: bootstrapSecret,
            createdAt: Date()
        ))
        try Task.checkCancellation()
        return ProvisionedDroplet(droplet: created, bootstrapSecret: bootstrapSecret, resolvedDomain: resolvedDomain)
    }
}

extension CloudDeployModel {
    func waitAndBootstrapDroplet(
        provisioned: ProvisionedDroplet,
        token: String,
        generation: UInt64
    ) async throws -> (DropletSummary, MoltisBootstrapInfo) {
        if deployGeneration == generation {
            deployingName = provisioned.droplet.name
            activeStep = .waitingForIP(name: provisioned.droplet.name)
            liveActivity.updateStep(.deploying, stepNumber: 1)
        }
        let active: DropletSummary
        if let existingIP = provisioned.droplet.ipv4, !existingIP.isEmpty {
            active = provisioned.droplet
        } else {
            active = try await client.waitForPublicIP(token: token, dropletID: provisioned.droplet.id)
        }
        upsertDroplet(active)
        guard let ipAddress = active.ipv4 else { throw DigitalOceanClient.Failure.noPublicIP }
        updatePendingDeploymentIP(ipAddress, for: active.id)
        let serverURL = provisioned.resolvedDomain.map { "https://\($0)" }
            ?? "https://\(ipAddress.replacingOccurrences(of: ".", with: "-")).sslip.io"

        if deployGeneration == generation {
            activeStep = .bootingAndInstalling(ip: ipAddress, serverURL: serverURL, status: nil)
            liveActivity.updateStep(.deploying, stepNumber: 2)
        }
        let info = try await client.pollBootstrap(
            serverURL: serverURL,
            bootstrapSecret: provisioned.bootstrapSecret,
            expectedIP: provisioned.resolvedDomain == nil ? ipAddress : nil,
            onGatewayUp: { [weak self] in
                Task { @MainActor in
                    self?.handleGatewayUp(ip: ipAddress, serverURL: serverURL, generation: generation)
                }
            },
            onStatus: { [weak self] status in
                Task { @MainActor in
                    self?.handleBootstrapStatus(status, ip: ipAddress, serverURL: serverURL, generation: generation)
                }
            }
        )
        return (active, info)
    }

    func handleGatewayUp(ip: String, serverURL: String, generation: UInt64) {
        guard deployGeneration == generation else { return }
        let current = activeStep?.bootstrapStatus
        activeStep = .waitingForGateway(ip: ip, serverURL: serverURL, status: current)
        liveActivity.updateStep(.deploying, stepNumber: 3)
    }

    func handleBootstrapStatus(
        _ status: BootstrapStatus,
        ip: String,
        serverURL: String,
        generation: UInt64
    ) {
        guard deployGeneration == generation else { return }
        if case .waitingForGateway = activeStep {
            activeStep = .waitingForGateway(ip: ip, serverURL: serverURL, status: status)
        } else {
            activeStep = .bootingAndInstalling(ip: ip, serverURL: serverURL, status: status)
        }
    }

    func completeDeployment(
        info: MoltisBootstrapInfo,
        droplet: DropletSummary,
        region: String,
        generation: UInt64,
        authManager: AuthManager
    ) throws {
        try Task.checkCancellation()
        if deployGeneration == generation { activeStep = .connecting }
        guard let parsedURL = URL(string: info.serverURL) else {
            throw DigitalOceanClient.Failure.invalidResponse
        }
        let saved = authManager.saveCloudServer(
            serverURL: parsedURL,
            apiKey: info.apiKey,
            serverName: info.serverName,
            activate: false
        )
        upsertDroplet(droplet)
        clearPendingDeployment()
        if deployGeneration == generation {
            completedServer = saved
            completedServerName = info.serverName
            completedServerURL = info.serverURL
            serverName = MoltisCloudInit.defaultServerName(region: region)
            liveActivity.endActivity(success: true)
            finishDeploy(for: generation)
        }
    }

    func cleanupCancelledDroplet(_ droplet: DropletSummary?, bearer: String?) {
        guard let droplet, let bearer else { return }
        let dropletID = droplet.id
        let apiClient = client
        Task.detached { [weak self] in
            if (try? await apiClient.destroyDroplet(token: bearer, id: dropletID)) != nil {
                await MainActor.run { [weak self] in
                    self?.catalog.droplets.removeAll { $0.id == dropletID }
                    if self?.pendingDeployment?.dropletID == dropletID {
                        self?.clearPendingDeployment()
                    }
                }
            }
        }
    }

    func upsertDroplet(_ droplet: DropletSummary) {
        if let idx = catalog.droplets.firstIndex(where: { $0.id == droplet.id }) {
            catalog.droplets[idx] = droplet
        } else {
            catalog.droplets.insert(droplet, at: 0)
        }
    }

    func startElapsedTimer(for generation: UInt64) {
        timerTask?.cancel()
        timerTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self, self.deployGeneration == generation else { break }
                self.elapsedSeconds += 1
            }
        }
    }

    func finishDeploy(for generation: UInt64) {
        guard deployGeneration == generation else { return }
        deployTask = nil
        clearDeployUI()
    }

    func beginDeployBackgroundTask() {
        endDeployBackgroundTask()
        backgroundTaskID = UIApplication.shared.beginBackgroundTask(withName: "Deploy Moltis Server") { [weak self] in
            Task { @MainActor in
                self?.endDeployBackgroundTask()
            }
        }
    }

    func endDeployBackgroundTask() {
        guard backgroundTaskID != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTaskID)
        backgroundTaskID = .invalid
    }
}
