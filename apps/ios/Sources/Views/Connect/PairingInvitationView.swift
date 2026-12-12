import SwiftUI

struct PairingInvitationView: View {
    let invitation: PairingInvitation
    @Environment(\.dismiss) private var dismiss

    private var fingerprint: String {
        let bytes = invitation.hostFingerprint
        return stride(from: 0, to: bytes.count, by: 4).map { offset in
            bytes[offset..<(offset + 4)].map { String(format: "%02x", $0) }.joined()
        }.joined(separator: " ")
    }

    var body: some View {
        NavigationStack {
            List {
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
                Text("Connecting with this invitation requires a build with relay enrollment support.")
                    .foregroundStyle(.secondary)
            }
            .navigationTitle("Pairing invitation")
            .toolbar { Button("Done") { dismiss() } }
        }
    }
}
