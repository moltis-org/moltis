import SwiftUI
import UIKit

/// Sign in to a membership provider (ChatGPT, Copilot) through the gateway's
/// `providers.oauth.*` RPCs. Browser flows may redirect to the gateway's
/// localhost callback, so the final URL can be pasted back here.
struct MembershipSignInSheet: View {
    @EnvironmentObject var providerStore: ProviderStore
    @Environment(\.openURL) private var openURL

    @State private var callback = ""
    @State private var copied = false
    @State private var safari: SafariDestination?

    var body: some View {
        NavigationStack {
            Form {
                if let signIn = providerStore.signIn {
                    Section {
                        SettingsRowLabel(
                            title: signIn.provider.title,
                            symbol: signIn.provider.symbol,
                            color: GatewaySettingsCategory.assistant.tint,
                            subtitle: signIn.provider.membershipSubtitle
                        )
                    }
                    content(for: signIn)
                }
                InlineFeedbackSection(status: nil, error: providerStore.errorMessage)
            }
            .navigationTitle("Sign In")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(isFinished ? "Done" : "Cancel") { providerStore.cancelSignIn() }
                }
            }
        }
        .presentationDetents([.large])
        .sheet(
            item: $safari,
            onDismiss: { Task { await providerStore.checkSignInStatus() } },
            content: { destination in SafariView(url: destination.url).ignoresSafeArea() }
        )
    }

    private var isFinished: Bool {
        if case .succeeded = providerStore.signIn?.phase { return true }
        return false
    }

    @ViewBuilder
    private func content(for signIn: ProviderSignIn) -> some View {
        switch signIn.phase {
        case .starting:
            progressRow("Contacting your gateway…")
        case .completing:
            progressRow("Finishing sign-in…")
        case .waiting(.deviceCode(let code, let url)):
            deviceCodeSections(code: code, url: url, provider: signIn.provider)
        case .waiting(.browser(let url)):
            browserSections(url: url, provider: signIn.provider)
        case .waiting(.alreadyAuthenticated), .succeeded:
            Section {
                Label("Signed in to \(signIn.provider.title)", systemImage: "checkmark.circle.fill")
                    .font(.headline)
                    .foregroundStyle(MoltisTokens.StatusInk.idle)
                Text("Models from \(signIn.provider.title) are now available in the model picker.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                Button("Done") { providerStore.cancelSignIn() }
                    .buttonStyle(.borderedProminent)
            }
        case .failed(let message):
            Section {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(MoltisTokens.StatusInk.blocked)
                Button("Try Again") {
                    Task { await providerStore.startSignIn(signIn.provider) }
                }
            }
        }
    }

    private func progressRow(_ text: String) -> some View {
        Section {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text(text).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private func deviceCodeSections(code: String, url: URL?, provider: GatewayProvider) -> some View {
        Section {
            Button {
                copy(code)
            } label: {
                HStack {
                    Text(code)
                        .font(.title.monospaced().weight(.bold))
                        .foregroundStyle(.primary)
                        .textSelection(.enabled)
                    Spacer()
                    Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                        .font(.subheadline.weight(.medium))
                }
                .padding(.vertical, MoltisTokens.Space.sm)
            }
            .accessibilityLabel("Copy code \(code)")
            if let url {
                Button {
                    copy(code)
                    safari = SafariDestination(url: url)
                } label: {
                    Label("Open Sign-In Page", systemImage: "safari.fill")
                }
            }
        } header: {
            Text("Your Code")
        } footer: {
            Text("Open the sign-in page, enter this code and approve Moltis. This sheet updates by itself.")
        }
        waitingRow(provider)
    }

    @ViewBuilder
    private func browserSections(url: URL, provider: GatewayProvider) -> some View {
        Section {
            Button {
                safari = SafariDestination(url: url)
            } label: {
                Label("Open Sign-In Page", systemImage: "safari.fill")
            }
            Button {
                openURL(url)
            } label: {
                Label("Open in Safari", systemImage: "arrow.up.forward.app")
            }
        } header: {
            Text("1. Sign in")
        } footer: {
            Text("Sign in with your \(provider.title) account in the browser.")
        }

        Section {
            SecureField("Paste the URL you were redirected to", text: $callback)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textContentType(.oneTimeCode)
            PasteButton(payloadType: String.self) { values in
                if let first = values.first { callback = first }
            }
            Button("Finish Sign-In") {
                let value = callback
                callback = ""
                Task { await providerStore.completeSignIn(callback: value) }
            }
            .disabled(callback.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        } header: {
            Text("2. Paste the redirect")
        } footer: {
            Text(
                "If the browser ends on a page that cannot load (such as localhost), "
                    + "copy its full address and paste it here. It contains a one-time code."
            )
        }
        waitingRow(provider)
    }

    private func waitingRow(_ provider: GatewayProvider) -> some View {
        Section {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text("Waiting for \(provider.title) to confirm…")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func copy(_ code: String) {
        UIPasteboard.general.string = code
        copied = true
    }
}
