import SwiftUI

struct PairingInvitationView: View {
    let invitation: PairingInvitation
    let comparison: PairingComparison?
    @Environment(\.dismiss) private var dismiss

    init(invitation: PairingInvitation, comparison: PairingComparison? = nil) {
        self.invitation = invitation
        self.comparison = comparison
    }

    @ViewBuilder
    private func instructions(at date: Date) -> some View {
        if date >= invitation.expiresAt {
            Label(PairingInvitation.Failure.expired.localizedDescription, systemImage: "clock.badge.exclamationmark")
                .foregroundStyle(.orange)
        } else if let comparison {
            if let code = try? comparison.displayCode(for: invitation, at: date) {
                VStack(alignment: .leading, spacing: 8) {
                    Text(verbatim: code)
                        .font(.largeTitle.monospacedDigit())
                        .accessibilityLabel(code.map(String.init).joined(separator: " "))
                    Text("Compare these digits with the host. Approve on the host only if both codes match.")
                }
            } else {
                Text(PairingInvitation.Failure.identityChanged.localizedDescription)
                    .foregroundStyle(.red)
            }
        } else {
            Text("This build can preview the invitation. Connecting requires relay enrollment support.")
                .foregroundStyle(.secondary)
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
            .toolbar { Button("Done") { dismiss() } }
        }
    }
}
