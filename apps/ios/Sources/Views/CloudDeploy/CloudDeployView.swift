import SwiftUI

/// Pages pushed from the Cloud Deploy form.
enum CloudDeployPage: Hashable {
    case size
    case region
    case details
    case token
    case onboarding
}

/// Deploys a self-hosted Moltis assistant on a DigitalOcean droplet with
/// automatic Caddy HTTPS, Docker sandboxing, and zero-touch iOS pairing.
struct CloudDeployView: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    @EnvironmentObject private var authManager: AuthManager
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var path: [CloudDeployPage] = []
    @State private var confirmingDestroy: DropletSummary?

    var body: some View {
        NavigationStack(path: $path) {
            ScrollViewReader { proxy in
                CloudDeployForm(confirmingDestroy: $confirmingDestroy)
                    .onChange(of: deploy.isDeploying) { _, deploying in
                        if deploying { scrollToTop(proxy) }
                    }
                    .onChange(of: deploy.completedServerName) { _, name in
                        if name != nil { scrollToTop(proxy) }
                    }
                    .onChange(of: deploy.deployErrorMessage) { _, error in
                        if error != nil { scrollToTop(proxy) }
                    }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                CloudDeployActionBar(
                    useToken: { path.append(.token) },
                    deployServer: { deploy.deploy(into: authManager) },
                    setupAssistant: { path.append(.onboarding) }
                )
            }
            .navigationTitle("Deploy on DigitalOcean")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(deploy.isDeploying ? "Hide" : "Close") { dismiss() }
                }
            }
            .navigationDestination(for: CloudDeployPage.self) { page in
                destination(page)
            }
        }
        .task { await deploy.loadSavedTokenAndCatalog() }
        .onChange(of: deploy.tokenSaved) { _, saved in
            if saved, path.last == .token { path.removeLast() }
        }
        .alert(
            confirmingDestroy.map { "Destroy \($0.name)?" } ?? "",
            isPresented: Binding(
                get: { confirmingDestroy != nil },
                set: { if !$0 { confirmingDestroy = nil } }
            ),
            presenting: confirmingDestroy
        ) { droplet in
            Button("Destroy \(droplet.name)", role: .destructive) {
                Task { await deploy.destroyDroplet(droplet) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { droplet in
            Text("Permanently destroys \(droplet.sizeSlug) in \(droplet.region) on DigitalOcean and stops billing.")
        }
    }

    @ViewBuilder
    private func destination(_ page: CloudDeployPage) -> some View {
        switch page {
        case .size:
            CloudDeploySizePage(done: pop)
        case .region:
            CloudDeployRegionPage(done: pop)
        case .details:
            CloudDeployDetailsPage()
        case .token:
            CloudDeployTokenPage()
        case .onboarding:
            if let server = deploy.completedServer {
                PostDeployOnboardingView(server: server) {
                    deploy.startAnother()
                    dismiss()
                }
            } else {
                EmptyStateView(
                    symbol: "server.rack",
                    title: "Server Not Ready",
                    message: "Deploy a server first to configure your assistant."
                )
            }
        }
    }

    private func pop() {
        if !path.isEmpty { path.removeLast() }
    }

    private func scrollToTop(_ proxy: ScrollViewProxy) {
        withAnimation(reduceMotion ? nil : .snappy) {
            proxy.scrollTo(CloudDeployForm.topAnchor, anchor: .top)
        }
    }
}

// MARK: - Main Form

private struct CloudDeployForm: View {
    static let topAnchor = "cloud-deploy-top"

    @EnvironmentObject private var deploy: CloudDeployModel
    @Binding var confirmingDestroy: DropletSummary?

    var body: some View {
        List {
            Text("Your private Moltis assistant with Docker sandboxing & HTTPS, ready in ~2 minutes.")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .listRowBackground(Color.clear)
                .listRowInsets(
                    EdgeInsets(
                        top: 0,
                        leading: MoltisTokens.Space.xl,
                        bottom: 0,
                        trailing: MoltisTokens.Space.xl
                    )
                )
                .id(Self.topAnchor)

            CloudDeployStatusSection()

            if !deploy.isDeploying {
                serverSizeSection
                setupSection
            }

            CloudDeployRunningServersSection(confirmingDestroy: $confirmingDestroy)

            if deploy.tokenSaved, !deploy.isDeploying {
                CloudDeployAccountSection()
            }
        }
        .listStyle(.insetGrouped)
    }

    private var serverSizeSection: some View {
        Section("Server") {
            ForEach([DropletPreset.starter, .standard, .power]) { preset in
                presetRow(preset)
            }
            NavigationLink(value: CloudDeployPage.size) {
                CloudDeployRow(
                    title: "All Sizes",
                    detail: deploy.selectedSize?.specs ?? deploy.selectedSizeSlug,
                    symbol: "cpu.fill",
                    color: .indigo
                )
            }
            .accessibilityIdentifier("cloud-deploy-all-sizes")

            NavigationLink(value: CloudDeployPage.region) {
                CloudDeployRow(
                    title: deploy.regionName,
                    detail: "Region \(deploy.region)",
                    symbol: "globe.americas.fill",
                    color: MoltisTokens.Brand.digitalOcean
                )
            }
            .accessibilityIdentifier("cloud-deploy-region")
        }
    }

    private func presetRow(_ preset: DropletPreset) -> some View {
        let isSelected = deploy.selectedSizeSlug == preset.slug
        let liveSize = deploy.availableSizes.first { $0.slug == preset.slug } ?? preset.fallbackSize
        return Button {
            deploy.selectSize(preset.slug)
        } label: {
            HStack(spacing: MoltisTokens.Space.lg) {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text(preset.title)
                            .font(.body.weight(.medium))
                            .foregroundStyle(.primary)
                        if preset.isRecommended {
                            StatusPill(
                                text: "Recommended",
                                color: MoltisTokens.Brand.digitalOcean,
                                look: .tinted
                            )
                        }
                    }
                    Text(preset.subtitle)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    Text("\(liveSize.vcpus) vCPU · \(liveSize.memoryGB) GB · \(liveSize.diskGB) GB NVMe")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: MoltisTokens.Space.xxs) {
                    Text(deploy.price(of: liveSize))
                        .font(.subheadline.weight(.semibold).monospacedDigit())
                        .foregroundStyle(.primary)
                    if isSelected {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(MoltisTokens.Brand.digitalOcean)
                    }
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private var setupSection: some View {
        Section("Setup & Capabilities") {
            NavigationLink(value: CloudDeployPage.details) {
                CloudDeployRow(
                    title: "Name and Domain",
                    detail: detailsSummary,
                    symbol: "person.text.rectangle.fill",
                    color: .orange
                )
            }
            .accessibilityIdentifier("cloud-deploy-details")

            Toggle(isOn: $deploy.prepullSandboxImage) {
                CloudDeployRow(
                    title: "Docker Sandbox Image",
                    detail: "Pre-pulls ubuntu:25.10 for instant code execution",
                    symbol: "shippingbox.fill",
                    color: .teal
                )
            }

            Toggle(isOn: $deploy.enableHeadlessBrowser) {
                CloudDeployRow(
                    title: "Headless Browser",
                    detail: "Pre-pulls Chromium for web automation",
                    symbol: "safari.fill",
                    color: .purple
                )
            }
        }
    }

    private var detailsSummary: String {
        let parts = [deploy.serverName, deploy.customDomain]
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return parts.isEmpty ? "Auto-generated name" : parts.joined(separator: " · ")
    }
}

// MARK: - Sticky Bottom Action Bar

private struct CloudDeployActionBar: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    let useToken: () -> Void
    let deployServer: () -> Void
    let setupAssistant: () -> Void

    var body: some View {
        if !deploy.isDeploying {
            VStack(spacing: MoltisTokens.Space.md) {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: MoltisTokens.Space.lg) {
                        billingCaption
                        Spacer(minLength: 0)
                        priceReadout
                    }
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        priceReadout
                        billingCaption
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.horizontal, MoltisTokens.Space.xs)

                actionButtons
            }
            .padding(.horizontal, MoltisTokens.Space.xl)
            .padding(.vertical, MoltisTokens.Space.lg)
            .background(.regularMaterial)
            .overlay(alignment: .top) { Divider() }
            .dynamicTypeSize(...DynamicTypeSize.accessibility1)
        }
    }

    private var billingCaption: some View {
        Text("Billed by DigitalOcean until destroyed")
            .font(.footnote)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private var priceReadout: some View {
        if let size = deploy.selectedSize {
            Text("\(deploy.hourlyPrice(of: size)) · \(deploy.price(of: size))")
                .font(.subheadline.weight(.semibold).monospacedDigit())
        }
    }

    @ViewBuilder
    private var actionButtons: some View {
        if !deploy.tokenSaved, deploy.signingIn {
            wide {
                Button {} label: {
                    HStack(spacing: MoltisTokens.Space.md) {
                        ProgressView()
                        Text("Signing In…")
                    }
                    .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.digitalOcean)
                .disabled(true)

                Button("Cancel") { deploy.cancelSignIn() }
                    .moltisButtonKind(.quiet)
                    .accessibilityIdentifier("cloud-deploy-cancel-sign-in")
            }
        } else if !deploy.tokenSaved {
            wide {
                Button {
                    Task { await deploy.signInWithDigitalOcean() }
                } label: {
                    Text("Sign In with DigitalOcean").frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.digitalOcean)
                .accessibilityIdentifier("cloud-deploy-sign-in")

                Button("Use API Token", action: useToken)
                    .moltisButtonKind(.quiet)
                    .accessibilityIdentifier("cloud-deploy-use-token")
            }
        } else if deploy.completedServer != nil {
            wide {
                Button(action: setupAssistant) {
                    Label("Set Up Your Assistant", systemImage: "sparkles")
                        .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.accent)
                .accessibilityIdentifier("cloud-deploy-setup-assistant")

                Button("Deploy Another Server") { deploy.startAnother() }
                    .moltisButtonKind(.quiet)
            }
        } else {
            wide {
                Button(action: deployServer) {
                    Label("Deploy Moltis Server", systemImage: "bolt.fill")
                        .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.digitalOcean)
                .disabled(!deploy.canDeploy || deploy.selectedSize == nil)
                .accessibilityIdentifier("cloud-deploy-button")
            }
        }
    }

    private func wide<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        VStack(spacing: MoltisTokens.Space.xs) { content() }
            .controlSize(.large)
    }
}
