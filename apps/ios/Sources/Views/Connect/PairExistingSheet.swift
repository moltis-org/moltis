import SwiftUI

/// Pairing sheet modeled on Sheprd's `PairView`: live nearby Moltis discovery,
/// built-in QR camera scanner, clipboard paste / link entry, and manual URL
/// fallback.
struct PairExistingSheet: View {
    let savedServers: [ServerConnection]
    let onReconnectSaved: (ServerConnection) -> Void
    let onSubmitInvitation: (String) -> Void
    let onOpenManualURL: () -> Void

    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @EnvironmentObject private var bonjourBrowser: BonjourBrowser
    @State private var invitationLink = ""

    var body: some View {
        NavigationStack {
            Form {
                qrScannerSection

                pasteLinkSection

                nearbySection

                Section {
                    Button {
                        dismiss()
                        onOpenManualURL()
                    } label: {
                        Label("Connect by Server URL", systemImage: "link")
                    }
                }
            }
            .navigationTitle("Pair an Existing Moltis")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }

    private var qrScannerSection: some View {
        Section {
            QRCodeScannerView { code in
                dismiss()
                onSubmitInvitation(code)
            }
            .frame(height: 240)
            .listRowInsets(EdgeInsets())
        } header: {
            Text("Scan QR Code")
        } footer: {
            Text("Point the camera at the pairing QR shown in Moltis on your Mac to verify its fingerprint.")
        }
    }

    private var pasteLinkSection: some View {
        Section("Or Paste Pairing Link") {
            TextField("moltis-pair://...", text: $invitationLink)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()

            HStack {
                PasteButton(payloadType: String.self) { values in
                    if let first = values.first {
                        dismiss()
                        onSubmitInvitation(first)
                    }
                }

                Spacer()

                Button("Pair") {
                    dismiss()
                    onSubmitInvitation(invitationLink)
                }
                .buttonStyle(.borderedProminent)
                .tint(MoltisTokens.Brand.accentSolid)
                .disabled(invitationLink.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
    }

    private var nearbySection: some View {
        Section {
            ForEach(bonjourBrowser.servers) { server in
                let saved = ConnectURLHelper.matchingSavedServer(for: server, in: savedServers)
                if let saved {
                    Button {
                        dismiss()
                        onReconnectSaved(saved)
                    } label: {
                        nearbyRowContent(server: server, saved: saved)
                    }
                } else {
                    nearbyRowContent(server: server, saved: nil)
                }
            }

            if bonjourBrowser.servers.isEmpty {
                if bonjourBrowser.localNetworkBlocked {
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
                        Label("Local Network access is off", systemImage: "wifi.exclamationmark")
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(.orange)
                        Button("Open Settings") {
                            if let settingsURL = URL(string: UIApplication.openSettingsURLString) {
                                openURL(settingsURL)
                            }
                        }
                        .font(.footnote)
                    }
                } else {
                    HStack(spacing: MoltisTokens.Space.md) {
                        ProgressView()
                            .controlSize(.small)
                        Text("Looking for Moltis on your Wi-Fi…")
                            .foregroundStyle(.secondary)
                    }
                }
            }
        } header: {
            Text("Nearby on Wi-Fi")
        } footer: {
            Text(
                "Previously saved gateways can reconnect with one tap; "
                    + "new devices require QR pairing to verify identity."
            )
        }
    }

    private func nearbyRowContent(server: DiscoveredServer, saved: ServerConnection?) -> some View {
        HStack(spacing: MoltisTokens.Space.lg) {
            if let saved {
                Text(saved.displayEmoji)
                    .font(.title3)
            } else {
                Image(systemName: "desktopcomputer")
                    .foregroundStyle(MoltisTokens.Brand.accent)
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(saved?.name ?? server.name)
                    .foregroundStyle(.primary)
                Text(server.displayAddress)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Spacer()

            if saved != nil {
                StatusPill(
                    text: "Reconnect",
                    color: MoltisTokens.Status.idle,
                    ink: MoltisTokens.StatusInk.idle,
                    look: .tinted
                )
            } else {
                StatusPill(
                    text: "Scan QR",
                    color: MoltisTokens.Status.unknown,
                    look: .neutral
                )
            }
        }
    }
}
