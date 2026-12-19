import AuthenticationServices
import Foundation
import UIKit

extension CloudDeployModel {
    func loadPendingDeployment() {
        guard let data = KeychainHelper.load(key: Self.pendingDeployKeychainKey),
              let decoded = try? JSONDecoder().decode(PendingCloudDeployment.self, from: data) else {
            return
        }
        pendingDeployment = decoded
    }

    func savePendingDeployment(_ pending: PendingCloudDeployment) {
        pendingDeployment = pending
        if let data = try? JSONEncoder().encode(pending) {
            _ = KeychainHelper.save(key: Self.pendingDeployKeychainKey, data: data, deviceOnly: true)
        }
    }

    func updatePendingDeploymentIP(_ ipAddress: String, for dropletID: Int) {
        guard var current = pendingDeployment, current.dropletID == dropletID else { return }
        guard current.publicIP != ipAddress else { return }
        current.publicIP = ipAddress
        savePendingDeployment(current)
    }

    func clearPendingDeployment() {
        pendingDeployment = nil
        KeychainHelper.delete(key: Self.pendingDeployKeychainKey)
    }

    /// Resumes pairing for a droplet whose bootstrap was interrupted by app
    /// termination or a transient network error, without creating a second server.
    func resumePendingDeployment(into authManager: AuthManager) {
        guard !isDeploying, tokenSaved, let pending = pendingDeployment else { return }
        deployGeneration &+= 1
        let gen = deployGeneration
        accountErrorMessage = nil
        deployErrorMessage = nil
        completedServer = nil
        completedServerName = nil
        completedServerURL = nil
        deployingName = pending.serverName
        activeStep = .waitingForIP(name: pending.serverName)
        elapsedSeconds = 0
        startElapsedTimer(for: gen)
        beginDeployBackgroundTask()
        liveActivity.startActivity(initialStep: .deploying)

        let accountGen = accountGeneration
        deployTask = Task { [weak self] in
            await self?.runResumePipeline(
                pending: pending,
                generation: gen,
                accountGeneration: accountGen,
                authManager: authManager
            )
        }
    }

    private func runResumePipeline(
        pending: PendingCloudDeployment,
        generation: UInt64,
        accountGeneration: UInt64,
        authManager: AuthManager
    ) async {
        do {
            let bearer = try await resolveBearerToken(expectedGeneration: accountGeneration)
            let droplet = catalog.droplets.first { $0.id == pending.dropletID } ?? DropletSummary(
                id: pending.dropletID,
                name: pending.serverName,
                status: "active",
                region: pending.region,
                sizeSlug: selectedSizeSlug,
                vcpus: 0,
                memoryMB: 0,
                ipv4: pending.publicIP,
                createdAt: ""
            )
            let provisioned = ProvisionedDroplet(
                droplet: droplet,
                bootstrapSecret: pending.bootstrapSecret,
                resolvedDomain: pending.customDomain
            )
            let (active, info) = try await waitAndBootstrapDroplet(
                provisioned: provisioned,
                token: bearer,
                generation: generation
            )
            try completeDeployment(
                info: info,
                droplet: active,
                region: pending.region,
                generation: generation,
                authManager: authManager
            )
        } catch {
            if Self.isCancellationError(error) {
                finishDeploy(for: generation)
            } else if deployGeneration == generation {
                deployErrorMessage = error.localizedDescription
                liveActivity.endActivity(success: false)
                finishDeploy(for: generation)
            }
        }
    }
}

final class CloudWebAuthAnchor: NSObject, ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        if let window = scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.flatMap(\.windows).first {
            return window
        }
        return scenes.first.map { UIWindow(windowScene: $0) } ?? ASPresentationAnchor()
    }
}
