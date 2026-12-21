import SwiftUI

struct QuickAskSheet: View {
    let assistantEmoji: String
    let assistantName: String
    @Binding var draft: String
    let onSend: (String) -> Void
    let onVoice: () -> Void

    @Environment(\.dismiss) private var dismiss
    @FocusState private var isFocused: Bool

    private var canSend: Bool {
        !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: MoltisTokens.Space.xl) {
                HStack(spacing: MoltisTokens.Space.md) {
                    Text(assistantEmoji)
                        .font(.title2)
                    Text("Ask \(assistantName)")
                        .font(.headline)
                    Spacer()
                }

                TextField("Ask anything…", text: $draft, axis: .vertical)
                    .lineLimit(2...6)
                    .focused($isFocused)
                    .padding(MoltisTokens.Space.lg)
                    .background(
                        Color(uiColor: .secondarySystemGroupedBackground),
                        in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
                    )

                HStack {
                    Button {
                        onVoice()
                    } label: {
                        Label("Voice Talk", systemImage: "waveform")
                    }
                    .moltisButtonKind(.secondary)

                    Spacer()

                    Button {
                        onSend(draft)
                    } label: {
                        Label("Send", systemImage: "arrow.up")
                    }
                    .moltisButtonKind(.prominent)
                    .tint(MoltisTokens.Brand.accent)
                    .disabled(!canSend)
                }

                Spacer(minLength: 0)
            }
            .padding(MoltisTokens.Space.xl)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .onAppear { isFocused = true }
        }
        .presentationDetents([.fraction(0.38), .medium])
        .presentationDragIndicator(.visible)
    }
}
