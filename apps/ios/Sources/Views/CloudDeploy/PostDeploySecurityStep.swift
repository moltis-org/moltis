import SwiftUI

/// Step 1: Security & Passkey — clearly explains that the droplet is already
/// protected with a random password saved on the server + paired iOS Keychain key,
/// and lets the user add a Face ID passkey or set their own password.
struct PostDeploySecurityStep: View {
    @ObservedObject var model: PostDeployOnboardingModel

    @State private var revealPassword = false
    @State private var copiedPassword = false
    @State private var copiedRecovery = false
    @State private var showChangePassword = false
    @State private var currentPassword = ""
    @State private var passkeyPassword = ""
    @State private var newPassword = ""
    @State private var confirmPassword = ""

    var body: some View {
        List {
            protectionBannerSection

            if let generated = model.bootstrapPassword, !generated.isEmpty {
                savedPasswordSection(generated)
            }

            if !model.authStatus.hasPasskey {
                passkeySection
            }
            customPasswordSection

            if let recoveryKey = model.vaultRecoveryKey {
                recoveryKeySection(recoveryKey)
            }
        }
        .listStyle(.insetGrouped)
    }

    private var protectionBannerSection: some View {
        Section {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                BannerCard(
                    symbol: "checkmark.shield.fill",
                    tint: MoltisTokens.Status.done,
                    title: "Already Protected with a Random Password",
                    message: "A unique 192-bit random password was generated and saved on your server, "
                        + "and this iPhone is paired with a scoped Keychain API key."
                )

                HStack(spacing: MoltisTokens.Space.sm) {
                    StatusPill(text: "HTTPS Active", color: MoltisTokens.Status.done, look: .tinted)
                    StatusPill(
                        text: model.customPasswordSaved ? "Custom Password" : "Random Password Saved",
                        color: MoltisTokens.Status.idle,
                        look: .tinted
                    )
                    if model.authStatus.hasPasskey {
                        StatusPill(text: "Passkey Added", color: MoltisTokens.Brand.accent, look: .tinted)
                    }
                }
            }
            .listRowInsets(EdgeInsets())
            .listRowBackground(Color.clear)
        }
    }

    private func savedPasswordSection(_ generated: String) -> some View {
        Section {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                HStack(spacing: MoltisTokens.Space.md) {
                    Text(revealPassword ? generated : String(repeating: "•", count: 20))
                        .font(.callout.monospaced())
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .textSelection(.enabled)

                    Spacer(minLength: 0)

                    Button {
                        revealPassword.toggle()
                    } label: {
                        Image(systemName: revealPassword ? "eye.slash" : "eye")
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(revealPassword ? "Hide password" : "Reveal password")
                }

                Button {
                    model.copySensitiveToClipboard(generated)
                    copiedPassword = true
                    Task {
                        try? await Task.sleep(for: .seconds(3))
                        copiedPassword = false
                    }
                } label: {
                    Label(
                        copiedPassword ? "Copied (Auto-Clears in 60s)" : "Copy Generated Password",
                        systemImage: copiedPassword ? "checkmark" : "doc.on.doc"
                    )
                    .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.secondary)
                .controlSize(.regular)
            }
            .padding(.vertical, MoltisTokens.Space.xs)
        } header: {
            Text("Server Admin Password")
        } footer: {
            Text("Save this in Apple Passwords or your password manager for web sign-in, "
                 + "or add a passkey / set your own password below. It is cleared from iPhone memory after setup.")
        }
    }

    private var passkeySection: some View {
        Section {
            HStack(spacing: MoltisTokens.Space.lg) {
                SettingsIcon(symbol: "faceid", color: MoltisTokens.Brand.accent)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text("Add a Passkey")
                            .font(.body.weight(.semibold))
                        StatusPill(text: "Recommended", color: MoltisTokens.Brand.accent, look: .tinted)
                    }
                    Text("Use Face ID or iCloud Keychain to sign in to \(model.serverHost).")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.vertical, MoltisTokens.Space.xxs)

            if model.bootstrapPassword == nil {
                SecureField("Current Server Password", text: $passkeyPassword)
                    .textContentType(.password)
            }

            Button {
                let password = model.bootstrapPassword ?? passkeyPassword
                passkeyPassword = ""
                Task { await model.addPasskey(password: password) }
            } label: {
                Label("Add Passkey", systemImage: "person.badge.key.fill")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accent)
            .controlSize(.regular)
            .disabled(model.isBusy || (model.bootstrapPassword == nil && passkeyPassword.isEmpty))
            .accessibilityIdentifier("onboarding-add-passkey")
        } header: {
            Text("Passwordless Web Sign-In")
        } footer: {
            if model.bootstrapPassword != nil {
                Text("Moltis uses the generated password automatically. Confirm the passkey to return here.")
            } else {
                Text("Enter your current server password to authorize this passkey.")
            }
        }
    }

    private var customPasswordSection: some View {
        Section {
            Button {
                withAnimation(.snappy) { showChangePassword.toggle() }
            } label: {
                HStack(spacing: MoltisTokens.Space.lg) {
                    SettingsIcon(symbol: "key.fill", color: MoltisTokens.Brand.digitalOcean)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        Text("Set Your Own Password")
                            .foregroundStyle(.primary)
                        Text(model.customPasswordSaved
                             ? "Custom password active on server"
                             : "Replace the generated random password")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: showChangePassword ? "chevron.up" : "chevron.down")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if showChangePassword {
                if model.bootstrapPassword == nil {
                    SecureField("Current Password", text: $currentPassword)
                        .textContentType(.password)
                }
                SecureField("New Password (min 12 characters)", text: $newPassword)
                    .textContentType(.newPassword)
                SecureField("Confirm New Password", text: $confirmPassword)
                    .textContentType(.newPassword)

                Button {
                    Task {
                        let current = model.bootstrapPassword ?? currentPassword
                        let saved = await model.changeServerPassword(
                            currentPassword: current,
                            newPassword: newPassword,
                            confirmPassword: confirmPassword
                        )
                        if saved {
                            currentPassword = ""
                            newPassword = ""
                            confirmPassword = ""
                            showChangePassword = false
                        }
                    }
                } label: {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        if model.isBusy { ProgressView() }
                        Text(model.isBusy ? "Updating Password…" : "Save New Password")
                    }
                    .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.secondary)
                .disabled(model.isBusy || newPassword.count < 12 || newPassword != confirmPassword)
            }
        } header: {
            Text("Optional Password Update")
        } footer: {
            Text("You can also keep the generated random password and continue immediately.")
        }
    }

    private func recoveryKeySection(_ recoveryKey: String) -> some View {
        Section {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                Label("Vault Recovery Key", systemImage: "lock.doc.fill")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(MoltisTokens.Status.working)

                Text(recoveryKey)
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
                    .padding(MoltisTokens.Space.md)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 8))

                Button {
                    model.copySensitiveToClipboard(recoveryKey)
                    copiedRecovery = true
                } label: {
                    Label(
                        copiedRecovery ? "Recovery Key Copied" : "Copy Recovery Key",
                        systemImage: copiedRecovery ? "checkmark" : "doc.on.doc"
                    )
                    .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.secondary)
            }
            .padding(.vertical, MoltisTokens.Space.xs)
        } footer: {
            Text("Store this key safely. It unlocks your encrypted vault if you forget your password.")
        }
    }
}
