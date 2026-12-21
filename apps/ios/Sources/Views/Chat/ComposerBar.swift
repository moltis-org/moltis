import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

// MARK: - Glass Capsule Composer Bar

struct ComposerBar: View {
    @EnvironmentObject var chatStore: ChatStore
    @EnvironmentObject var connectionStore: ConnectionStore

    var isFocused: FocusState<Bool>.Binding
    var skills: [ComposerChoice] = []
    var onExecuteCommand: (ComposerChoice) -> Void
    var onOpenTalk: () -> Void

    @State private var showPalette = false
    @State private var paletteTab: ComposerTab = .commands
    @State private var showPhotosPicker = false
    @State private var selectedPhotoItem: PhotosPickerItem?
    @State private var showCamera = false
    @State private var showFileImporter = false
    @State private var fileImportRevision: UUID?
    @State private var attachmentLoading = false
    @State private var attachmentError: String?

    private var allChoices: [ComposerChoice] {
        ComposerChoice.allChoices(skills: skills)
    }

    private var slashMatches: [ComposerChoice] {
        ComposerChoice.filterInlineSlash(draft: chatStore.draftMessage, choices: allChoices)
    }

    private var trimmedDraft: String {
        chatStore.draftMessage.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var hasDraftContent: Bool {
        !trimmedDraft.isEmpty || chatStore.attachment != nil
    }

    private var canSend: Bool {
        connectionStore.state.isConnected
            && chatStore.sessionReady
            && !chatStore.sending
            && hasDraftContent
    }

    private var canPaste: Bool {
        let board = UIPasteboard.general
        return (board.hasImages && chatStore.attachment == nil) || board.hasStrings
    }

    var body: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            SlashAutocompleteStrip(
                matches: slashMatches,
                isBusy: chatStore.isStreaming || chatStore.sending,
                onBrowse: { tab in
                    paletteTab = tab
                    isFocused.wrappedValue = false
                    showPalette = true
                },
                onPick: { handleChoice($0) }
            )
            .transition(.move(edge: .bottom).combined(with: .opacity))

            attachmentStatusRow
            capsuleRow
        }
        .padding(.bottom, MoltisTokens.Space.md)
        .padding(.top, MoltisTokens.Space.xs)
        .animation(.snappy(duration: MoltisTokens.Motion.quick), value: slashMatches.count)
        .sheet(isPresented: $showPalette) {
            ComposerPaletteView(
                agentName: connectionStore.agentName ?? "Moltis",
                choices: allChoices,
                attachmentFull: chatStore.attachment != nil || !chatStore.sessionReady,
                canPaste: canPaste,
                isBusy: chatStore.isStreaming || chatStore.sending,
                selectedTab: $paletteTab
            ) { handlePaletteAction($0) }
        }
        .photosPicker(isPresented: $showPhotosPicker, selection: $selectedPhotoItem, matching: .images)
        .onChange(of: selectedPhotoItem) { _, newItem in
            guard let newItem else { return }
            loadPickedPhoto(newItem)
        }
        .fullScreenCover(isPresented: $showCamera) {
            CameraImagePicker { image in
                showCamera = false
                if let image { attachUIImage(image, prefix: "camera") }
            }
            .ignoresSafeArea()
        }
        .fileImporter(isPresented: $showFileImporter, allowedContentTypes: [.data]) { result in
            handleFileImport(result)
        }
        .alert("Cannot attach file", isPresented: Binding(
            get: { attachmentError != nil },
            set: { if !$0 { attachmentError = nil } }
        )) {
            Button("OK") { attachmentError = nil }
        } message: {
            Text(attachmentError ?? "")
        }
    }

    @ViewBuilder
    private var attachmentStatusRow: some View {
        if attachmentLoading {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView().controlSize(.small)
                Text("Preparing attachment...").font(.caption).foregroundStyle(.secondary)
                Spacer()
            }
            .padding(.horizontal, MoltisTokens.Space.xl)
        } else {
            AttachmentPreview()
        }
    }

    private var capsuleRow: some View {
        HStack(alignment: .bottom, spacing: MoltisTokens.Space.md) {
            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                isFocused.wrappedValue = false
                showPalette = true
            } label: {
                Image(systemName: "plus")
                    .font(.system(size: MoltisTokens.Icon.md, weight: .semibold))
                    .foregroundStyle(.primary)
                    .frame(width: MoltisTokens.Size.composerButton, height: MoltisTokens.Size.composerButton)
                    .background(.quaternary.opacity(0.55), in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(chatStore.sending || !chatStore.sessionReady)
            .accessibilityLabel("Attachments, commands, and skills")

            TextField("Message...", text: $chatStore.draftMessage, axis: .vertical)
                .textFieldStyle(.plain)
                .font(.body)
                .lineLimit(1...5)
                .focused(isFocused)
                .padding(.vertical, MoltisTokens.Space.md)
                .frame(minHeight: MoltisTokens.Size.composerButton)
                .onSubmit { submitCurrentDraft() }

            trailingActionButton
        }
        .padding(.horizontal, MoltisTokens.Space.sm)
        .padding(.vertical, MoltisTokens.Space.sm)
        .moltisGlassCapsule()
        .overlay {
            Capsule().stroke(Color.primary.opacity(0.10), lineWidth: 0.75)
        }
        .shadow(color: .black.opacity(0.10), radius: 12, x: 0, y: 4)
        .padding(.horizontal, MoltisTokens.Space.lg)
    }

    @ViewBuilder
    private var trailingActionButton: some View {
        let size = MoltisTokens.Size.composerButton
        if chatStore.isStreaming {
            Button {
                UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                Task { await chatStore.abortGeneration() }
            } label: {
                Image(systemName: "stop.fill")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(.white)
                    .frame(width: size, height: size)
                    .background(MoltisTokens.StatusSolid.blocked, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Stop response")
        } else if hasDraftContent {
            Button(action: submitCurrentDraft) {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(canSend ? .white : .secondary)
                    .frame(width: size, height: size)
                    .background(
                        canSend ? MoltisTokens.Brand.accentSolid : Color(uiColor: .systemGray5),
                        in: Circle()
                    )
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
            .accessibilityLabel("Send message")
        } else {
            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                isFocused.wrappedValue = false
                onOpenTalk()
            } label: {
                Image(systemName: "waveform")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(MoltisTokens.Brand.accentInk)
                    .frame(width: size, height: size)
                    .background(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint), in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open Voice Talk")
        }
    }
}

// MARK: - ComposerBar actions & media handling

extension ComposerBar {
    private func submitCurrentDraft() {
        let lower = trimmedDraft.lowercased()
        if chatStore.attachment == nil,
           let matchedCommand = ComposerChoice.builtInCommands.first(where: { $0.title == lower }) {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            chatStore.draftMessage = ""
            onExecuteCommand(matchedCommand)
            return
        }
        guard canSend else { return }
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        Task { await chatStore.sendMessage() }
    }

    private func handleChoice(_ choice: ComposerChoice) {
        if choice.executesImmediately {
            chatStore.draftMessage = ""
            onExecuteCommand(choice)
        } else {
            chatStore.draftMessage = choice.insertText
            isFocused.wrappedValue = true
        }
    }

    private func handlePaletteAction(_ action: ComposerPaletteAction) {
        showPalette = false
        switch action {
        case .photos:
            Task {
                try? await Task.sleep(for: .milliseconds(250))
                showPhotosPicker = true
            }
        case .camera:
            Task {
                try? await Task.sleep(for: .milliseconds(250))
                showCamera = true
            }
        case .files:
            fileImportRevision = chatStore.selectionRevision
            Task {
                try? await Task.sleep(for: .milliseconds(250))
                showFileImporter = true
            }
        case .paste:
            handlePaste()
        case .pick(let choice):
            handleChoice(choice)
        }
    }

    private func handlePaste() {
        let board = UIPasteboard.general
        if chatStore.attachment == nil, let image = board.image {
            attachUIImage(image, prefix: "pasted")
        } else if let text = board.string, !text.isEmpty {
            chatStore.draftMessage = chatStore.draftMessage.isEmpty ? text : "\(chatStore.draftMessage)\n\(text)"
            isFocused.wrappedValue = true
        }
    }

    private func loadPickedPhoto(_ item: PhotosPickerItem) {
        let revision = chatStore.selectionRevision
        attachmentLoading = true
        Task {
            defer {
                attachmentLoading = false
                selectedPhotoItem = nil
            }
            do {
                guard let data = try await item.loadTransferable(type: Data.self) else {
                    throw ChatAttachment.Failure.invalid
                }
                guard revision == chatStore.selectionRevision else { return }
                let timestamp = Int(Date().timeIntervalSince1970)
                let prepared: ChatAttachment
                if let uiImage = UIImage(data: data), let jpeg = uiImage.jpegData(compressionQuality: 0.85) {
                    prepared = try ChatAttachment(name: "photo-\(timestamp).jpg", data: jpeg)
                } else {
                    prepared = try ChatAttachment(name: "photo-\(timestamp).dat", data: data)
                }
                if revision == chatStore.selectionRevision { chatStore.attachment = prepared }
            } catch {
                if revision == chatStore.selectionRevision { attachmentError = error.localizedDescription }
            }
        }
    }

    private func attachUIImage(_ image: UIImage, prefix: String) {
        guard let jpeg = image.jpegData(compressionQuality: 0.85) else {
            attachmentError = ChatAttachment.Failure.invalid.localizedDescription
            return
        }
        do {
            let name = "\(prefix)-\(Int(Date().timeIntervalSince1970)).jpg"
            chatStore.attachment = try ChatAttachment(name: name, data: jpeg)
        } catch {
            attachmentError = error.localizedDescription
        }
    }

    private func handleFileImport(_ result: Result<URL, Error>) {
        guard let revision = fileImportRevision, revision == chatStore.selectionRevision else { return }
        attachmentLoading = true
        Task {
            defer { attachmentLoading = false }
            do {
                let file = try await ChatAttachment.read(result.get())
                if revision == chatStore.selectionRevision { chatStore.attachment = file }
            } catch {
                if revision == chatStore.selectionRevision { attachmentError = error.localizedDescription }
            }
        }
    }
}

// MARK: - Camera image picker bridge

private struct CameraImagePicker: UIViewControllerRepresentable {
    let onFinish: (UIImage?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onFinish: onFinish) }

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let picker = UIImagePickerController()
        picker.sourceType = .camera
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ uiViewController: UIImagePickerController, context: Context) {}

    final class Coordinator: NSObject, UINavigationControllerDelegate, UIImagePickerControllerDelegate {
        let onFinish: (UIImage?) -> Void
        init(onFinish: @escaping (UIImage?) -> Void) { self.onFinish = onFinish }

        func imagePickerController(
            _ picker: UIImagePickerController,
            didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            onFinish(info[.originalImage] as? UIImage)
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
            onFinish(nil)
        }
    }
}
