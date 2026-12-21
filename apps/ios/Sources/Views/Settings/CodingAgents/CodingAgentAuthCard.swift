import SwiftUI
import UIKit

/// Sign-in methods and in-progress state for one managed coding agent.
/// Supports browser OAuth, device codes and API-key or code entry.
struct CodingAgentAuthCard: View {
    @EnvironmentObject var store: CodingAgentStore
    let agent: ManagedAgent

    @State private var codeInput = ""
    @State private var copiedCode = false
    @State private var safari: SafariDestination?

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
            HStack(spacing: MoltisTokens.Space.md) {
                Image(systemName: "person.badge.key.fill")
                    .foregroundStyle(MoltisTokens.Brand.accent)
                Text("Sign in to \(agent.name)")
                    .font(.subheadline.weight(.semibold))
                Spacer()
                if agent.auth?.isInProgress == true {
                    Button("Cancel") { Task { await store.cancelAuth(agentID: agent.id) } }
                        .font(.caption)
                }
            }

            if let membership = agent.membership {
                Label(membership, systemImage: "creditcard.fill")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
            }

            if agent.installed {
                authContent
            } else {
                installContent
            }

            loginHint
        }
        .padding(MoltisTokens.Space.lg)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md))
        .overlay(
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.md)
                .stroke(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tintBorder), lineWidth: 1)
        )
        .sheet(item: $safari) { destination in
            SafariView(url: destination.url).ignoresSafeArea()
        }
    }

    @ViewBuilder
    private var authContent: some View {
        switch agent.auth {
        case .inProgress(let progress):
            inProgress(progress)
        case .failed(let message):
            Label(message, systemImage: "exclamationmark.triangle.fill")
                .font(.caption)
                .foregroundStyle(MoltisTokens.StatusInk.blocked)
            methodButtons
        case .succeeded, .unknown, nil:
            Text(
                agent.authenticated
                    ? "Sign in again or replace the API key \(agent.name) uses."
                    : "Choose how \(agent.name) signs in on your gateway."
            )
            .font(.caption)
            .foregroundStyle(.secondary)
            methodButtons
        }
    }

    /// Shown until the agent is installed on the gateway; sign-in follows automatically.
    @ViewBuilder
    private var installContent: some View {
        if agent.isInstalling || store.startingInstalls.contains(agent.id) {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text(agent.install.detail ?? "Installing \(agent.name) on your gateway…")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        } else if agent.installable {
            if agent.install.state == .failed, let detail = agent.install.detail, !detail.isEmpty {
                Label(detail, systemImage: "exclamationmark.triangle.fill")
                    .font(.caption)
                    .foregroundStyle(MoltisTokens.StatusInk.blocked)
            }
            Button {
                Task { await store.install(agent) }
            } label: {
                Label(
                    agent.install.state == .failed ? "Retry Install" : "Install \(agent.name)",
                    systemImage: "arrow.down.circle.fill"
                )
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accent)
        } else {
            Label("\(agent.name) is not installed on your gateway.", systemImage: "shippingbox")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    @ViewBuilder
    private func inProgress(_ progress: ManagedAgentAuthState.InProgress) -> some View {
        if !progress.instructions.isEmpty {
            Text(progress.instructions)
                .font(.caption)
                .foregroundStyle(.secondary)
        }

        if let userCode = progress.userCode, !userCode.isEmpty {
            userCodeButton(userCode)
        }

        if let raw = progress.url, let url = URL(string: raw) {
            Button {
                if let code = progress.userCode, !code.isEmpty { copy(code) }
                safari = SafariDestination(url: url)
            } label: {
                Label("Open Sign-In Page", systemImage: "safari.fill")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .tint(MoltisTokens.Brand.accent)
        }

        if progress.expectsCode {
            codeEntry(label: progress.codeLabel)
        } else {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text(
                    progress.url == nil && progress.userCode == nil
                        ? "Waiting for sign-in link…" : "Waiting for confirmation…"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
    }

    private func userCodeButton(_ userCode: String) -> some View {
            Button {
                copy(userCode)
            } label: {
                HStack {
                    Text(userCode).font(.title3.monospaced().weight(.bold))
                    Spacer()
                    Label(copiedCode ? "Copied" : "Copy code", systemImage: copiedCode ? "checkmark" : "doc.on.doc")
                        .font(.caption.weight(.medium))
                }
                .padding(.horizontal, MoltisTokens.Space.lg)
                .padding(.vertical, MoltisTokens.Space.md)
                .background(
                    MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint),
                    in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm)
                )
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Copy code \(userCode)")
    }

    private func codeEntry(label: String?) -> some View {
            HStack(spacing: MoltisTokens.Space.md) {
                SecureField(label ?? "Code or API key", text: $codeInput)
                    .textFieldStyle(.roundedBorder)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.done)
                    .onSubmit(submit)
                Button("Submit", action: submit)
                    .buttonStyle(.borderedProminent)
                    .tint(MoltisTokens.Brand.accent)
                    .disabled(codeInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
    }

    private var methodButtons: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            ForEach(agent.authMethods) { method in
                Button {
                    codeInput = ""
                    copiedCode = false
                    Task { await store.startAuth(agentID: agent.id, methodID: method.id) }
                } label: {
                    HStack {
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                            Text(method.name).font(.subheadline.weight(.medium))
                            if let description = method.description, !description.isEmpty {
                                Text(description).font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        Image(systemName: method.kind.symbol)
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
            }
        }
    }

    @ViewBuilder
    private var loginHint: some View {
        if let hint = agent.loginHint, !hint.isEmpty {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                Text(loginHintTitle)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Text((try? AttributedString(markdown: hint)) ?? AttributedString(hint))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
        }
    }

    private var loginHintTitle: String {
        if !agent.installed, !agent.installable { return "Set it up on the gateway host" }
        return agent.authMethods.isEmpty ? "Sign in on the gateway host" : "Or sign in on the gateway host"
    }

    private func submit() {
        let value = codeInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        codeInput = ""
        Task { await store.submitAuth(agentID: agent.id, code: value) }
    }

    private func copy(_ code: String) {
        UIPasteboard.general.string = code
        copiedCode = true
    }
}
