import SwiftUI
import UIKit

// MARK: - Composer palette (+ sheet)

struct ComposerPaletteView: View {
    let agentName: String
    let choices: [ComposerChoice]
    let attachmentFull: Bool
    let canPaste: Bool
    let isBusy: Bool
    @Binding var selectedTab: ComposerTab
    let onSelect: (ComposerPaletteAction) -> Void

    @State private var query = ""
    @State private var detent: PresentationDetent = .fraction(0.68)
    @FocusState private var isSearching: Bool

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: MoltisTokens.Space.xl) {
                    if !isSearching {
                        quickActionRow
                    }

                    Picker("Browse", selection: $selectedTab) {
                        ForEach(ComposerTab.allCases) { tab in
                            Text(tab.rawValue).tag(tab)
                        }
                    }
                    .pickerStyle(.segmented)

                    searchBar
                    resultsList
                }
                .padding(.horizontal, MoltisTokens.Space.xl)
                .padding(.top, MoltisTokens.Space.xxxl)
                .padding(.bottom, MoltisTokens.Space.xl)
            }
            .scrollDismissesKeyboard(.interactively)
            .background(Color(uiColor: .systemBackground))
            .onChange(of: isSearching) { _, focused in
                if focused { detent = .large }
            }
            .onChange(of: selectedTab) { _, _ in
                query = ""
            }
        }
        .presentationDetents([.fraction(0.68), .large], selection: $detent)
        .presentationDragIndicator(.visible)
    }

    private var quickActionRow: some View {
        HStack(alignment: .top, spacing: MoltisTokens.Space.md) {
            quickTile("Photos", symbol: "photo.on.rectangle") {
                onSelect(.photos)
            }
            .disabled(attachmentFull)
            .opacity(attachmentFull ? 0.45 : 1)

            if UIImagePickerController.isSourceTypeAvailable(.camera) {
                quickTile("Camera", symbol: "camera") {
                    onSelect(.camera)
                }
                .disabled(attachmentFull)
                .opacity(attachmentFull ? 0.45 : 1)
            }

            quickTile("Files", symbol: "folder") {
                onSelect(.files)
            }
            .disabled(attachmentFull)
            .opacity(attachmentFull ? 0.45 : 1)

            quickTile("Paste", symbol: "doc.on.clipboard") {
                onSelect(.paste)
            }
            .disabled(!canPaste)
            .opacity(canPaste ? 1 : 0.45)
        }
    }

    private var searchBar: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(.secondary)
            TextField("Search \(selectedTab.rawValue.lowercased())", text: $query)
                .focused($isSearching)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
            if !query.isEmpty {
                Button {
                    query = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .frame(minHeight: MoltisTokens.Size.tapTarget)
        .background(.quaternary.opacity(0.65), in: Capsule())
    }

    private var resultsList: some View {
        let rows = choices.filter { $0.tab == selectedTab && $0.matches(query: query, inline: false) }
        return LazyVStack(alignment: .leading, spacing: 0) {
            Text(sectionHeading)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.bottom, MoltisTokens.Space.xs)

            if rows.isEmpty {
                Text(query.isEmpty ? emptyTabMessage : "No matching \(selectedTab.rawValue.lowercased())")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, MoltisTokens.Space.xl)
            } else {
                ForEach(rows) { row in
                    ComposerChoiceRow(choice: row, isBusy: isBusy) {
                        onSelect(.pick(row))
                    }
                    Divider()
                }
            }
        }
    }

    private var sectionHeading: String {
        switch selectedTab {
        case .commands: "\(agentName) commands"
        case .skills: "Available skills"
        case .shortcuts: "Quick prompts"
        }
    }

    private var emptyTabMessage: String {
        switch selectedTab {
        case .commands: "No commands available"
        case .skills: "No skills loaded on this gateway"
        case .shortcuts: "No shortcuts available"
        }
    }

    private func quickTile(_ label: String, symbol: String, action: @escaping () -> Void) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            VStack(spacing: MoltisTokens.Space.sm) {
                Image(systemName: symbol)
                    .font(.title3.weight(.medium))
                    .foregroundStyle(.primary)
                    .frame(width: 58, height: 58)
                    .background(.quaternary.opacity(0.7), in: Circle())
                Text(label)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Choice row & inline slash strip

struct ComposerChoiceRow: View {
    let choice: ComposerChoice
    let isBusy: Bool
    let onPick: () -> Void

    private var isWaiting: Bool {
        isBusy && choice.tab == .commands && choice.executesImmediately
    }

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            onPick()
        } label: {
            HStack(spacing: MoltisTokens.Space.lg) {
                Image(systemName: choice.icon)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(MoltisTokens.Brand.accentInk)
                    .frame(width: MoltisTokens.Space.xxxl)

                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(choice.title)
                        .font(choice.tab == .commands
                            ? .body.monospaced().weight(.semibold)
                            : .body.weight(.semibold))
                        .foregroundStyle(.primary)

                    if isWaiting || !choice.detail.isEmpty {
                        Text(isWaiting ? "Available when this turn finishes" : choice.detail)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                }

                Spacer(minLength: MoltisTokens.Space.sm)

                Image(systemName: choice.executesImmediately ? "bolt.fill" : "arrow.up.left")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.vertical, MoltisTokens.Space.md)
            .frame(minHeight: MoltisTokens.Size.tapTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isWaiting)
        .opacity(isWaiting ? 0.5 : 1)
    }
}

struct SlashAutocompleteStrip: View {
    let matches: [ComposerChoice]
    let isBusy: Bool
    let onBrowse: (ComposerTab) -> Void
    let onPick: (ComposerChoice) -> Void

    var body: some View {
        if !matches.isEmpty {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(ComposerTab.allCases) { tab in
                        let rows = matches.filter { $0.tab == tab }
                        if !rows.isEmpty {
                            HStack {
                                Text(tab.rawValue)
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                Spacer()
                                Button("See All") {
                                    onBrowse(tab)
                                }
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(MoltisTokens.Brand.accentInk)
                            }
                            .padding(.top, MoltisTokens.Space.md)
                            .padding(.bottom, MoltisTokens.Space.xs)

                            ForEach(rows.prefix(3)) { row in
                                ComposerChoiceRow(choice: row, isBusy: isBusy) {
                                    onPick(row)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, MoltisTokens.Space.xl)
                .padding(.bottom, MoltisTokens.Space.sm)
            }
            .frame(maxHeight: 220)
            .scrollBounceBehavior(.basedOnSize)
            .moltisGlassCard(cornerRadius: MoltisTokens.Radius.lg)
            .overlay {
                RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                    .stroke(Color.primary.opacity(0.10), lineWidth: 0.75)
            }
            .shadow(color: .black.opacity(0.12), radius: 12, x: 0, y: 4)
            .padding(.horizontal, MoltisTokens.Space.lg)
        }
    }
}
