import SwiftUI

/// Banners and live progress card at the top of the Cloud Deploy form.
struct CloudDeployStatusSection: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    @EnvironmentObject private var authManager: AuthManager

    var body: some View {
        if let error = deploy.accountErrorMessage {
            banner(id: "cloud-deploy-account-error") {
                BannerCard(
                    symbol: "exclamationmark.triangle.fill",
                    tint: MoltisTokens.Status.blocked,
                    title: "DigitalOcean Sign-In Failed",
                    message: error
                )
            }
        }
        if let error = deploy.deployErrorMessage {
            banner(id: "cloud-deploy-error") {
                BannerCard(
                    symbol: "exclamationmark.triangle.fill",
                    tint: MoltisTokens.Status.blocked,
                    title: "Deploy Failed",
                    message: error
                )
            }
        }
        if !deploy.isDeploying, deploy.tokenSaved {
            ForEach(deploy.pendingDeployments) { pending in
                banner(id: "cloud-deploy-resume-\(pending.dropletID)") {
                    BannerCard(
                        symbol: "arrow.trianglehead.2.clockwise.rotate.90.circle.fill",
                        tint: MoltisTokens.Brand.digitalOcean,
                        title: "Resume Pairing \(pending.serverName)",
                        message: pending.resolvedServerURL.map {
                            "Your droplet is already provisioned at \($0). "
                                + "Resume pairing without creating a new server."
                        } ?? "Your droplet was already created. Resume pairing without creating a new server.",
                        primary: MoltisSurfaceAction(label: "Resume Pairing") {
                            deploy.resumePendingDeployment(pending, into: authManager)
                        },
                        secondary: MoltisSurfaceAction(label: "Dismiss") {
                            deploy.removePendingDeployment(for: pending.dropletID)
                        }
                    )
                }
            }
        }
        if let name = deploy.completedServerName {
            banner(id: "cloud-deploy-completed") {
                BannerCard(
                    symbol: "checkmark.circle.fill",
                    tint: MoltisTokens.Status.idle,
                    title: "\(name) Is Live",
                    message: deploy.completedServerURL.map { "Paired securely over HTTPS at \($0)." }
                        ?? "Paired with this device."
                )
            }
        }
        if let step = deploy.activeStep {
            CloudDeployProgressSection(step: step, elapsedSeconds: deploy.elapsedSeconds) {
                deploy.cancelDeploy()
            }
        }
    }

    private func banner(id: String, @ViewBuilder _ content: () -> some View) -> some View {
        Section {
            content()
                .accessibilityIdentifier(id)
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
        }
    }
}

private struct CloudDeployProgressSection: View {
    let step: CloudDeployStep
    let elapsedSeconds: Int
    let cancel: () -> Void

    @ScaledMetric(relativeTo: .subheadline) private var markSize = MoltisTokens.Icon.sm

    var body: some View {
        Section("Deploying") {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
                HStack(alignment: .firstTextBaseline, spacing: MoltisTokens.Space.lg) {
                    WorkingOrbit(color: MoltisTokens.Brand.digitalOcean)
                        .frame(width: markSize, height: markSize)
                    Text(step.title)
                        .font(.headline)
                    Spacer(minLength: 0)
                    Text("\(elapsedSeconds)s")
                        .font(.subheadline.monospacedDigit())
                        .foregroundStyle(.secondary)
                }

                ProgressView(value: step.progress)
                    .tint(MoltisTokens.Brand.digitalOcean)

                if let address = step.address {
                    Text(address)
                        .font(.footnote.monospaced())
                        .foregroundStyle(.secondary)
                }

                if let steps = step.bootstrapStatus?.steps, !steps.isEmpty {
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                        ForEach(steps) { item in
                            HStack(spacing: MoltisTokens.Space.md) {
                                stepIcon(item.state).frame(width: markSize, height: markSize)
                                Text(item.label)
                                    .font(.subheadline.weight(item.state == .running ? .semibold : .regular))
                                    .foregroundStyle(stepColor(item.state))
                            }
                            .accessibilityElement(children: .combine)
                        }
                    }
                }

                Text("You can tap Hide to keep this deploy running in the background.")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
            .padding(.vertical, MoltisTokens.Space.xs)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("cloud-deploy-progress")

            Button("Cancel Deploy", role: .destructive, action: cancel)
        }
    }

    private func stepColor(_ state: BootstrapStepState) -> Color {
        switch state {
        case .running: .primary
        case .failed: MoltisTokens.StatusInk.blocked
        case .done, .pending, .unknown: .secondary
        }
    }

    @ViewBuilder
    private func stepIcon(_ state: BootstrapStepState) -> some View {
        switch state {
        case .done:
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(MoltisTokens.Status.idle)
                .accessibilityLabel("Done")
        case .running:
            WorkingOrbit(color: MoltisTokens.Brand.digitalOcean)
        case .failed:
            Image(systemName: "xmark.circle.fill")
                .foregroundStyle(MoltisTokens.Status.blocked)
                .accessibilityLabel("Failed")
        case .pending, .unknown:
            Image(systemName: "circle")
                .foregroundStyle(.tertiary)
                .accessibilityLabel("Waiting")
        }
    }
}

/// Lists active `moltis-server` droplets on DigitalOcean with swipe-to-destroy.
struct CloudDeployRunningServersSection: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    @EnvironmentObject private var authManager: AuthManager
    @Binding var confirmingDestroy: DropletSummary?

    var body: some View {
        let droplets = deploy.catalog.droplets
        if !droplets.isEmpty {
            Section {
                ForEach(droplets) { droplet in
                    let pending = deploy.isDeploying ? nil : deploy.pendingDeployment(for: droplet.id)
                    HStack(spacing: MoltisTokens.Space.lg) {
                        Label {
                            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                                Text(droplet.name)
                                Text("\(droplet.vcpus) vCPU · \(droplet.memoryGB) GB · \(droplet.region)")
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                                if let ipAddress = droplet.ipv4 {
                                    Text(ipAddress)
                                        .font(.footnote.monospaced())
                                        .foregroundStyle(.secondary)
                                }
                            }
                        } icon: {
                            SettingsIcon(symbol: "server.rack", color: .gray)
                        }
                        Spacer(minLength: 0)
                        if let pending {
                            Button("Resume") {
                                deploy.resumePendingDeployment(pending, into: authManager)
                            }
                            .moltisButtonKind(.secondary)
                            .controlSize(.small)
                        }
                        if deploy.destroyingIDs.contains(droplet.id) {
                            ProgressView().accessibilityLabel("Destroying")
                        } else {
                            Button(role: .destructive) {
                                confirmingDestroy = droplet
                            } label: {
                                Image(systemName: "trash")
                                    .frame(
                                        minWidth: MoltisTokens.Size.tapTarget,
                                        minHeight: MoltisTokens.Size.tapTarget
                                    )
                            }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Destroy \(droplet.name)")
                        }
                    }
                    .swipeActions {
                        Button("Destroy", systemImage: "trash", role: .destructive) {
                            confirmingDestroy = droplet
                        }
                    }
                }
            } header: {
                Text("Running Servers")
            } footer: {
                Text("DigitalOcean bills each server by the hour until you destroy it.")
            }
        }
    }
}

/// DigitalOcean account status, catalog refresh, and sign out.
struct CloudDeployAccountSection: View {
    @EnvironmentObject private var deploy: CloudDeployModel

    var body: some View {
        Section("DigitalOcean Account") {
            CloudDeployRow(
                title: "DigitalOcean",
                detail: accountDetail,
                symbol: "cloud.fill",
                color: MoltisTokens.Brand.digitalOcean
            )
            Button {
                Task { await deploy.refreshCatalog() }
            } label: {
                if deploy.loadingCatalog {
                    HStack(spacing: MoltisTokens.Space.md) {
                        ProgressView()
                        Text("Refreshing…")
                    }
                } else {
                    Text("Refresh Catalog")
                }
            }
            .disabled(deploy.loadingCatalog)

            Button("Sign Out", role: .destructive) { deploy.forgetToken() }
                .accessibilityIdentifier("cloud-deploy-sign-out")
        }
    }

    private var accountDetail: String {
        if deploy.loadingCatalog { return "Loading sizes and servers…" }
        return deploy.isSignedInWithOAuth ? "Signed in via OAuth" : "API token saved in Keychain"
    }
}

/// Settings-style row with icon tile, title, and footnote detail.
struct CloudDeployRow: View {
    let title: String
    let detail: String
    let symbol: String
    let color: Color

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                Text(title)
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        } icon: {
            SettingsIcon(symbol: symbol, color: color)
        }
    }
}
