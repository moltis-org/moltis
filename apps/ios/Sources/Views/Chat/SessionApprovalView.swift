import SwiftUI

struct SessionApprovalView: View {
    @ObservedObject var store: ApprovalStore

    var body: some View {
        if let request = store.requests.first {
            VStack(alignment: .leading, spacing: 8) {
                Text("Command approval").font(.headline)
                ScrollView {
                    Text(request.command)
                        .font(.body.monospaced())
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 100)
                HStack {
                    Button("Deny", role: .destructive) {
                        Task { await store.resolve(request, decision: .denied) }
                    }
                    Button("Allow once") {
                        Task { await store.resolve(request, decision: .approved) }
                    }
                }
                .buttonStyle(.bordered)
                .disabled(store.resolving.contains(request.id))
            }
            .padding()
        }
        if let error = store.errorMessage {
            HStack {
                Text("Approvals: " + error).font(.footnote)
                Button("Refresh") { Task { await store.refresh() } }
            }
            .padding(.horizontal)
        }
    }
}
