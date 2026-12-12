import SwiftUI
import UniformTypeIdentifiers

struct AttachmentPicker: View {
    @EnvironmentObject private var chat: ChatStore
    @State private var showingFiles = false
    @State private var loading = false
    @State private var error: String?
    @State private var revision: UUID?

    var body: some View {
        Button {
            revision = chat.selectionRevision
            showingFiles = true
        } label: {
            if loading {
                ProgressView()
            } else {
                Image(systemName: "paperclip")
                    .font(.title3)
                    .frame(width: 36, height: 46)
            }
        }
        .disabled(loading || chat.sending || chat.attachment != nil || !chat.sessionReady)
        .accessibilityLabel("Attach a file")
        .fileImporter(isPresented: $showingFiles, allowedContentTypes: [.data]) { result in
            guard let revision, revision == chat.selectionRevision else { return }
            loading = true
            Task {
                defer { loading = false }
                do {
                    let file = try await ChatAttachment.read(result.get())
                    if revision == chat.selectionRevision { chat.attachment = file }
                } catch {
                    if revision == chat.selectionRevision { self.error = error.localizedDescription }
                }
            }
        }
        .alert("Cannot attach file", isPresented: Binding(
            get: { error != nil },
            set: { if !$0 { error = nil } }
        )) {
            Button("OK") { error = nil }
        } message: { Text(error ?? "") }
    }
}

struct AttachmentPreview: View {
    @EnvironmentObject private var chat: ChatStore

    var body: some View {
        if let file = chat.attachment {
            HStack {
                Label(file.name, systemImage: "doc").lineLimit(1).truncationMode(.middle)
                Spacer()
                Text(ByteCountFormatter.string(fromByteCount: Int64(file.data.count), countStyle: .file))
                    .foregroundStyle(.secondary)
                if chat.sending {
                    ProgressView()
                } else {
                    Button("Remove attachment", systemImage: "xmark.circle.fill") { chat.attachment = nil }
                        .labelStyle(.iconOnly)
                        .frame(width: 44, height: 44)
                }
            }
            .font(.callout)
            .padding(.horizontal, 16)
        }
    }
}
