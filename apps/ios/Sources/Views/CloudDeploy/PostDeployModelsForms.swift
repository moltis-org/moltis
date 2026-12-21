import SwiftUI

/// Inline configuration form for one LLM or Membership provider inside Step 3.
struct OnboardingProviderInlineForm: View {
    @ObservedObject var model: PostDeployOnboardingModel
    let provider: OnboardingLLMProvider
    let onSaved: () -> Void

    @State private var apiKey = ""
    @State private var baseURL = ""
    @State private var modelID = ""
    @State private var oauthCallback = ""
    @State private var copiedDeviceCode = false

    var body: some View {
        if model.oauthState?.providerID == provider.id, let oauth = model.oauthState {
            oauthFlowPanel(oauth)
        } else {
            switch provider.authMode {
            case .oauthDeviceFlow, .oauthBrowser:
                oauthLaunchButton
            case .copilotEnterprise:
                copilotEnterpriseForm
            case .apiKey:
                apiKeyForm
            }
        }
    }

    private var oauthLaunchButton: some View {
        Button {
            Task { await model.startProviderOAuth(provider: provider) }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                if model.isBusy { ProgressView() }
                Text(provider.authMode == .oauthDeviceFlow
                     ? "Start \(provider.displayName) Sign-In"
                     : "Sign In with \(provider.displayName)")
            }
            .frame(maxWidth: .infinity)
        }
        .moltisButtonKind(.prominent)
        .tint(provider.icon.color)
        .disabled(model.isBusy)
    }

    private var copilotEnterpriseForm: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Text("Sign in via GitHub Enterprise Copilot device flow (auto-detects your enterprise proxy), "
                 + "or connect a dedicated GHE Copilot endpoint with a token below.")
                .font(.footnote)
                .foregroundStyle(.secondary)

            Button {
                Task { await model.startProviderOAuth(provider: provider) }
            } label: {
                Label("Sign In with GitHub Device Flow", systemImage: "person.badge.key.fill")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(provider.icon.color)
            .disabled(model.isBusy)

            Divider()

            Text("Or use a custom GHE / Enterprise Copilot endpoint:")
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)

            TextField("https://copilot-api.your-company.ghe.com/v1", text: $baseURL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)

            SecureField(provider.placeholder, text: $apiKey)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()

            Button {
                Task {
                    let ok = await model.saveProviderAPIKey(
                        provider: provider,
                        apiKey: apiKey,
                        baseURL: baseURL,
                        model: modelID
                    )
                    if ok {
                        apiKey = ""
                        baseURL = ""
                        onSaved()
                    }
                }
            } label: {
                Text(model.isBusy ? "Saving…" : "Save Enterprise Endpoint")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.secondary)
            .disabled(model.isBusy || apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }

    private var apiKeyForm: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            SecureField(
                "\(provider.displayName) API Key",
                text: $apiKey,
                prompt: Text(verbatim: provider.placeholder)
            )
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .accessibilityIdentifier("onboarding-provider-key-\(provider.id)")

            if provider.supportsBaseURL {
                TextField(
                    "Base URL (optional)",
                    text: $baseURL,
                    prompt: Text(verbatim: provider.defaultBaseURL ?? "https://api.example.com/v1")
                )
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)
            }

            if provider.requiresModel {
                TextField("Default Model ID (e.g. llama-3.3-70b)", text: $modelID)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
            }

            if let keyURL = provider.keyURL, let url = URL(string: keyURL) {
                Link(destination: url) {
                    Label("Get key at \(provider.keyURLLabel ?? keyURL)", systemImage: "arrow.up.right.square")
                        .font(.footnote)
                }
            }

            saveKeyButton
        }
    }

    private var saveKeyButton: some View {
        Button {
            Task {
                let ok = await model.saveProviderAPIKey(
                    provider: provider,
                    apiKey: apiKey,
                    baseURL: baseURL,
                    model: modelID
                )
                if ok {
                    apiKey = ""
                    baseURL = ""
                    modelID = ""
                    onSaved()
                }
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                if model.isBusy { ProgressView() }
                Text(model.isBusy ? "Saving…" : "Save \(provider.displayName) Key")
            }
            .frame(maxWidth: .infinity)
        }
        .moltisButtonKind(.prominent)
        .tint(MoltisTokens.Brand.accent)
        .disabled(model.isBusy || apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
    }

    private func oauthFlowPanel(_ oauth: OnboardingOAuthState) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            if oauth.isDeviceFlow, let code = oauth.userCode {
                deviceCodeCard(code)
            }

            Button {
                Task { await model.openOAuthVerificationPage() }
            } label: {
                Label("Open Sign-In Page", systemImage: "safari.fill")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accent)

            if oauth.isDeviceFlow {
                HStack(spacing: MoltisTokens.Space.sm) {
                    ProgressView()
                    Text("Waiting for authorization…")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            } else {
                oauthCallbackInput
            }

            Button("Cancel Sign-In", role: .destructive) {
                model.cancelOAuth()
            }
            .font(.footnote)
        }
    }

    private func deviceCodeCard(_ code: String) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            Text("Enter this code on the provider verification page:")
                .font(.footnote)
                .foregroundStyle(.secondary)
            HStack {
                Text(code)
                    .font(.title3.bold().monospaced())
                    .textSelection(.enabled)
                Spacer(minLength: 0)
                Button(copiedDeviceCode ? "Copied" : "Copy") {
                    model.copySensitiveToClipboard(code)
                    copiedDeviceCode = true
                }
                .font(.footnote.weight(.semibold))
            }
            .padding(MoltisTokens.Space.md)
            .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 10))
        }
    }

    private var oauthCallbackInput: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            Text("Paste the redirect URL (or code#state) if localhost callback cannot reach your server:")
                .font(.caption)
                .foregroundStyle(.secondary)

            TextField("http://localhost:1455/auth/callback?code=…", text: $oauthCallback)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()

            Button {
                Task {
                    let ok = await model.completeProviderOAuth(callback: oauthCallback)
                    if ok {
                        oauthCallback = ""
                        onSaved()
                    }
                }
            } label: {
                Text(model.isBusy ? "Completing…" : "Submit Callback")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.secondary)
            .disabled(model.isBusy || oauthCallback.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }
}

/// Expandable row for adding any custom OpenAI-compatible gateway URL.
struct OnboardingCustomEndpointRow: View {
    @ObservedObject var model: PostDeployOnboardingModel
    @State private var isExpanded = false
    @State private var baseURL = ""
    @State private var apiKey = ""
    @State private var modelID = ""

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Button {
                withAnimation(.snappy) { isExpanded.toggle() }
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    OnboardingBrandIcon(
                        spec: OnboardingBrandIconSpec(assetName: nil, fallbackSymbol: "link", hexColor: 0x64748B)
                    )
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        Text("Custom OpenAI-Compatible Endpoint")
                            .foregroundStyle(.primary)
                        Text("Connect any vLLM, LiteLLM, Azure, or private gateway URL")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                Divider()
                TextField("Base URL (e.g. https://api.example.com/v1)", text: $baseURL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                SecureField("API Key", text: $apiKey)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                TextField("Default Model ID (optional)", text: $modelID)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()

                Button {
                    Task {
                        let ok = await model.saveCustomProvider(
                            baseURL: baseURL,
                            apiKey: apiKey,
                            model: modelID
                        )
                        if ok {
                            baseURL = ""
                            apiKey = ""
                            modelID = ""
                            isExpanded = false
                        }
                    }
                } label: {
                    Text(model.isBusy ? "Saving…" : "Add Custom Provider")
                        .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.secondary)
                .disabled(
                    model.isBusy
                        || baseURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        || apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                )
            }
        }
        .padding(.vertical, MoltisTokens.Space.xxs)
    }
}
