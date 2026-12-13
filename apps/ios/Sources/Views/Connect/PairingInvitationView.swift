import SwiftUI

struct PairingInvitationView: View {
    let invitation: PairingInvitation
    @EnvironmentObject private var authManager: AuthManager
    @Environment(\.dismiss) private var dismiss
    @State private var pairing = false
    @State private var code: String?
    @State private var failure: String?

    @MainActor
    private func enroll() async {
        guard pairing, #available(iOS 26, *) else { return }
        do {
            let server = try await RelayPair.enroll(invitation) { value in code = value }
            authManager.activatePair(server)
            dismiss()
        } catch {
            guard !Task.isCancelled else { return }
            failure = (error as? RelayError)?.errorDescription ??
                (error as? PairingInvitation.Failure)?.errorDescription ??
                "Could not pair. Check your Mac and create a new invitation."
            code = nil
            pairing = false
        }
    }

    @ViewBuilder
    private func instructions(at date: Date) -> some View {
        if date >= invitation.expiresAt {
            Label(PairingInvitation.Failure.expired.localizedDescription, systemImage: "clock.badge.exclamationmark")
                .foregroundStyle(.orange)
        } else if let failure {
            Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
        } else if let code {
            VStack(alignment: .leading, spacing: 8) {
                Text(verbatim: code)
                    .font(.largeTitle.monospacedDigit())
                    .accessibilityLabel(code.map(String.init).joined(separator: " "))
                Text("Approve on your Mac only if these six digits match. Otherwise cancel on both devices.")
            }
        } else if pairing {
            ProgressView("Contacting your Mac…")
        } else if #available(iOS 26, *) {
            if RelayPair.supports(invitation) {
                Text("Pair with a trusted Mac to read and send private chats through Sheprd Relay.")
                Button("Pair with Mac") { pairing = true }
                    .buttonStyle(.borderedProminent)
            } else {
                Text("This relay is not supported. Create a Sheprd Relay invitation on your Mac.")
            }
        } else {
            Text("Pairing requires iOS 26 or later. You can still connect using Tailscale.")
        }
    }

    private var fingerprint: String {
        let bytes = invitation.hostFingerprint
        return stride(from: 0, to: bytes.count, by: 4).map { offset in
            bytes[offset..<(offset + 4)].map { String(format: "%02x", $0) }.joined()
        }.joined(separator: " ")
    }

    var body: some View {
        NavigationStack {
            List {
                TimelineView(.explicit([Date(), invitation.expiresAt])) { context in
                    instructions(at: context.date)
                }
                Section("Host fingerprint") {
                    Text(fingerprint)
                        .font(.body.monospaced())
                        .textSelection(.enabled)
                }
                Section("Relays") {
                    ForEach(invitation.relays.indices, id: \.self) { index in
                        Text(invitation.relays[index].absoluteString)
                    }
                }
                LabeledContent("Expires") {
                    Text(invitation.expiresAt, format: .dateTime.hour().minute().second())
                }
            }
            .navigationTitle("Pairing invitation")
            .toolbar { Button(pairing ? "Cancel" : "Done") { dismiss() } }
            .task(id: pairing) { await enroll() }
        }
    }
}
