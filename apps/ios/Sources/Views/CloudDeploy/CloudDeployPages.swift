import SwiftUI

/// Searchable full catalog of DigitalOcean sizes grouped by assistant presets
/// and tier. Selecting a size returns to the deploy form.
struct CloudDeploySizePage: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    let done: () -> Void
    @State private var query = ""

    var body: some View {
        let found = DropletSizing.search(deploy.availableSizes, query: query)
        List {
            ForEach(Self.sections(found), id: \.title) { section in
                Section {
                    ForEach(section.sizes) { size in
                        CloudDeployChoiceRow(
                            title: "\(size.preset?.title ?? size.slug) · \(deploy.price(of: size))",
                            detail: "\(size.specs) · \(deploy.hourlyPrice(of: size))",
                            selected: deploy.selectedSizeSlug == size.slug
                        ) {
                            deploy.selectSize(size.slug)
                            done()
                        }
                    }
                } header: {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text(section.title)
                        Text("\(section.sizes.count)")
                            .foregroundStyle(.tertiary)
                            .monospacedDigit()
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .overlay {
            if found.isEmpty {
                EmptyStateView(
                    symbol: "magnifyingglass",
                    title: "No Matching Size",
                    message: "Try searching by vCPU, GB, tier, or slug (e.g. 4 vCPU or 8 GB)."
                )
            }
        }
        .searchable(
            text: $query,
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: "vCPU, GB, tier, or slug"
        )
        .autocorrectionDisabled()
        .textInputAutocapitalization(.never)
        .navigationTitle("All Sizes")
        .navigationBarTitleDisplayMode(.inline)
    }

    static func sections(_ sizes: [DropletSize]) -> [(title: String, sizes: [DropletSize])] {
        var result: [(title: String, sizes: [DropletSize])] = []
        let presets = sizes.filter { $0.preset != nil }
        if !presets.isEmpty { result.append(("Recommended Presets", presets)) }
        for size in sizes where size.preset == nil {
            if let index = result.firstIndex(where: { $0.title == size.tier }) {
                result[index].sizes.append(size)
            } else {
                result.append((size.tier, [size]))
            }
        }
        return result
    }
}

/// DigitalOcean datacenter region picker.
struct CloudDeployRegionPage: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    let done: () -> Void

    var body: some View {
        List(deploy.catalog.regions) { region in
            CloudDeployChoiceRow(
                title: region.name,
                detail: region.slug,
                selected: deploy.region == region.slug
            ) {
                deploy.selectRegion(region.slug)
                done()
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Region")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// Droplet hostname and optional custom domain for Let's Encrypt HTTPS.
struct CloudDeployDetailsPage: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    @FocusState private var focus: Field?

    private enum Field { case name, domain }

    var body: some View {
        Form {
            Section {
                TextField("Server name", text: $deploy.serverName, prompt: Text(verbatim: "moltis-nyc3-a1b2"))
                    .focused($focus, equals: .name)
                    .submitLabel(.next)
                    .onSubmit { focus = .domain }
                    .accessibilityIdentifier("cloud-deploy-name")
            } header: {
                Text("Server Name")
            } footer: {
                Text("Lowercase letters, numbers, and hyphens only.")
            }

            Section {
                TextField("Custom domain", text: $deploy.customDomain, prompt: Text(verbatim: "ai.example.com"))
                    .keyboardType(.URL)
                    .focused($focus, equals: .domain)
                    .submitLabel(.done)
                    .accessibilityIdentifier("cloud-deploy-domain")
            } header: {
                Text("Custom Domain")
            } footer: {
                Text("Optional. Leave blank to get an automatic HTTPS domain via sslip.io.")
            }
        }
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .navigationTitle("Name and Domain")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// DigitalOcean personal access token fallback stored in iOS Keychain.
struct CloudDeployTokenPage: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    @Environment(\.openURL) private var openURL
    @FocusState private var focused: Bool

    private var canSave: Bool {
        !deploy.loadingCatalog && !deploy.token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        Form {
            if let error = deploy.accountErrorMessage {
                Section {
                    BannerCard(
                        symbol: "exclamationmark.triangle.fill",
                        tint: MoltisTokens.Status.blocked,
                        title: "Token Rejected",
                        message: error
                    )
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
                    .accessibilityIdentifier("cloud-deploy-token-error")
                }
            }

            Section {
                SecureField("API token", text: $deploy.token, prompt: Text(verbatim: "dop_v1_…"))
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($focused)
                    .submitLabel(.done)
                    .onSubmit(save)
                    .accessibilityIdentifier("cloud-deploy-token")
            } header: {
                Text("DigitalOcean API Token")
            } footer: {
                Text("Saved in your iPhone Keychain (device-only). Requires Read & Write scope.")
            }

            Section {
                Button(action: save) {
                    if deploy.loadingCatalog {
                        HStack(spacing: MoltisTokens.Space.md) {
                            ProgressView()
                            Text("Verifying Token…")
                        }
                    } else {
                        Text("Save Token")
                    }
                }
                .disabled(!canSave)
                .accessibilityIdentifier("cloud-deploy-save-token")

                if let tokensURL = DigitalOceanConstants.tokensURL {
                    Button("Create a Token on DigitalOcean") { openURL(tokensURL) }
                }
            }
        }
        .navigationTitle("API Token")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { focused = true }
    }

    private func save() {
        guard canSave else { return }
        Task { await deploy.saveTokenAndRefresh() }
    }
}

// MARK: - Choice Row

private struct CloudDeployChoiceRow: View {
    let title: String
    let detail: String
    let selected: Bool
    let choose: () -> Void

    var body: some View {
        Button(action: choose) {
            HStack(spacing: MoltisTokens.Space.lg) {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(title).foregroundStyle(.primary)
                    Text(detail)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                if selected {
                    Image(systemName: "checkmark")
                        .foregroundStyle(MoltisTokens.Brand.digitalOcean)
                        .fontWeight(.semibold)
                }
            }
            .contentShape(Rectangle())
        }
        .tint(.primary)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
