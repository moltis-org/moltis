import SwiftUI

/// Searchable picker of every API-key provider the gateway offers.
struct AddAPIKeySheet: View {
    @Environment(\.dismiss) private var dismiss
    let providers: [GatewayProvider]

    @State private var query = ""

    private var filtered: [GatewayProvider] {
        ProviderGroups(providers).addableAPIKeys(matching: query)
    }

    var body: some View {
        NavigationStack {
            List {
                if filtered.isEmpty {
                    Text("No provider matches “\(query)”.")
                        .foregroundStyle(.secondary)
                }
                ForEach(filtered) { provider in
                    NavigationLink {
                        APIKeyFormView(provider: provider, onSaved: { dismiss() })
                    } label: {
                        HStack(spacing: MoltisTokens.Space.md) {
                            SettingsRowLabel(
                                title: provider.title,
                                symbol: provider.symbol,
                                color: provider.configured
                                    ? MoltisTokens.Status.idle : GatewaySettingsCategory.assistant.tint
                            )
                            if provider.configured {
                                ProviderStatePill(configured: true, label: "Active")
                            }
                        }
                    }
                }
            }
            .listStyle(.insetGrouped)
            .navigationTitle("Add API Key")
            .navigationBarTitleDisplayMode(.inline)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search providers")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }
}

/// Enter or rotate one provider's API key. The key is cleared once sent.
struct APIKeyFormView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var providerStore: ProviderStore

    let provider: GatewayProvider
    let onSaved: () -> Void

    @State private var apiKey = ""
    @State private var model = ""

    private var trimmed: String { apiKey.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var trimmedModel: String { model.trimmingCharacters(in: .whitespacesAndNewlines) }
    /// Providers without model discovery (e.g. Venice) add no models unless one
    /// is configured, so the first save must name one.
    private var needsModel: Bool { provider.requiresModel && !provider.configured }
    private var isSaving: Bool { providerStore.actionInFlight.contains("save-\(provider.name)") }

    var body: some View {
        Form {
            Section {
                SecureField(
                    "\(provider.title) API Key",
                    text: $apiKey,
                    prompt: Text(verbatim: provider.keyPlaceholder)
                )
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textContentType(.password)
                .submitLabel(.done)
                .onSubmit(save)

                if provider.requiresModel {
                    TextField(
                        "Model ID",
                        text: $model,
                        prompt: Text(needsModel ? "Model ID (required)" : "Model ID (optional)")
                    )
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.done)
                    .onSubmit(save)
                }

                Button(action: save) {
                    HStack(spacing: MoltisTokens.Space.md) {
                        if isSaving { ProgressView().controlSize(.small) }
                        Text(provider.configured ? "Replace Key" : "Save Key")
                    }
                }
                .disabled(
                    (!connectionStore.isDemoMode && !connectionStore.state.isConnected)
                        || (trimmed.isEmpty && !provider.keyOptional)
                        || (needsModel && trimmedModel.isEmpty)
                        || isSaving
                )
            } header: {
                Text(provider.configured ? "Rotate Key" : "API Key")
            } footer: {
                Text(footer)
            }

            InlineFeedbackSection(status: nil, error: providerStore.errorMessage)
        }
        .navigationTitle(provider.title)
        .navigationBarTitleDisplayMode(.inline)
    }

    private var footer: String {
        let storage = connectionStore.isDemoMode
            ? "In Demo Mode, API keys are never transmitted or persisted."
            : "Sent directly to your gateway. It is never stored on this iPhone."
        guard provider.requiresModel else { return storage }
        return "\(provider.title) does not list its models automatically. "
            + "Enter the model ID to use, as shown in your \(provider.title) account. " + storage
    }

    private func save() {
        let key = trimmed
        let modelID = trimmedModel
        guard !key.isEmpty || provider.keyOptional else { return }
        guard !needsModel || !modelID.isEmpty else { return }
        apiKey = ""
        Task {
            if await providerStore.saveKey(
                provider: provider, apiKey: key, model: modelID.isEmpty ? nil : modelID
            ) {
                model = ""
                onSaved()
            }
        }
    }
}
