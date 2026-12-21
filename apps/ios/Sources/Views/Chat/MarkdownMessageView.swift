import SwiftUI
import UIKit

// MARK: - SwiftUI Markdown renderer

struct MarkdownMessageView: View {
    let text: String

    private var blocks: [MarkdownBlock] {
        MarkdownParser.parse(text)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                blockView(block)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .tint(MoltisTokens.Brand.accentInk)
    }

    @ViewBuilder
    private func blockView(_ block: MarkdownBlock) -> some View {
        switch block {
        case .heading(let level, let content):
            inlineMarkdownText(content)
                .font(headingFont(for: level))
                .foregroundStyle(.primary)
                .padding(.top, level <= 2 ? MoltisTokens.Space.xs : MoltisTokens.Space.xxs)
                .textSelection(.enabled)
        case .paragraph(let content):
            inlineMarkdownText(content)
                .font(.body)
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        case .codeBlock(let language, let code):
            MarkdownCodeBlockView(language: language, code: code)
        case .bulletList(let items):
            bulletListView(items)
        case .numberedList(let items):
            numberedListView(items)
        case .blockquote(let lines):
            blockquoteView(lines)
        case .horizontalRule:
            Divider().padding(.vertical, MoltisTokens.Space.xs)
        case .table(let headers, let rows):
            MarkdownTableView(headers: headers, rows: rows)
        }
    }

    private func bulletListView(_ items: [String]) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                HStack(alignment: .firstTextBaseline, spacing: MoltisTokens.Space.md) {
                    Circle()
                        .fill(MoltisTokens.Brand.accentInk)
                        .frame(width: 5, height: 5)
                        .offset(y: -2)
                    inlineMarkdownText(item)
                        .font(.body)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
        }
    }

    private func numberedListView(_ items: [NumberedListItem]) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                HStack(alignment: .firstTextBaseline, spacing: MoltisTokens.Space.md) {
                    Text("\(item.number).")
                        .font(.callout.monospacedDigit().weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(minWidth: 20, alignment: .trailing)
                    inlineMarkdownText(item.text)
                        .font(.body)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
        }
    }

    private func blockquoteView(_ lines: [String]) -> some View {
        HStack(alignment: .top, spacing: MoltisTokens.Space.md) {
            Capsule()
                .fill(MoltisTokens.Brand.accent.opacity(0.65))
                .frame(width: MoltisTokens.Size.statusRail)
            inlineMarkdownText(lines.joined(separator: "\n"))
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .padding(.vertical, MoltisTokens.Space.xs)
        .padding(.horizontal, MoltisTokens.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            MoltisTokens.Brand.accent.opacity(0.06),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
        )
    }

    private func headingFont(for level: Int) -> Font {
        switch level {
        case 1: .title3.weight(.bold)
        case 2: .headline.weight(.bold)
        default: .subheadline.weight(.semibold)
        }
    }

    private func inlineMarkdownText(_ raw: String) -> Text {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
        if let attributed = try? AttributedString(markdown: raw, options: options) {
            return Text(attributed)
        }
        return Text(raw)
    }
}

// MARK: - Code block card

struct MarkdownCodeBlockView: View {
    let language: String?
    let code: String

    @State private var copied = false

    private var languageLabel: String {
        guard let language, !language.isEmpty else { return "code" }
        return language.lowercased()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: MoltisTokens.Space.md) {
                Text(languageLabel)
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, MoltisTokens.Space.md)
                    .padding(.vertical, 3)
                    .background(.quaternary.opacity(0.7), in: Capsule())

                Spacer()

                Button {
                    copyCode()
                } label: {
                    HStack(spacing: MoltisTokens.Space.xs) {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                            .font(.caption2.weight(.semibold))
                        Text(copied ? "Copied" : "Copy")
                            .font(.caption2.weight(.semibold))
                    }
                    .foregroundStyle(copied ? MoltisTokens.StatusInk.done : .secondary)
                    .padding(.horizontal, MoltisTokens.Space.md)
                    .padding(.vertical, MoltisTokens.Space.xs)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Copy code")
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.sm)
            .background(Color.primary.opacity(0.04))

            Divider()

            ScrollView(.horizontal, showsIndicators: false) {
                Text(code)
                    .font(.system(.footnote, design: .monospaced))
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .padding(MoltisTokens.Space.lg)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .background(
            Color(uiColor: .secondarySystemGroupedBackground),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                .stroke(Color.primary.opacity(0.10), lineWidth: 0.75)
        }
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous))
    }

    private func copyCode() {
        UIPasteboard.general.string = code
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        withAnimation(.easeInOut(duration: MoltisTokens.Motion.leave)) {
            copied = true
        }
        Task {
            try? await Task.sleep(for: .seconds(1.8))
            withAnimation(.easeInOut(duration: MoltisTokens.Motion.leave)) {
                copied = false
            }
        }
    }
}

// MARK: - Compact Markdown table

struct MarkdownTableView: View {
    let headers: [String]
    let rows: [[String]]

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
                GridRow {
                    ForEach(Array(headers.enumerated()), id: \.offset) { _, header in
                        inlineCell(header)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.primary)
                            .padding(.horizontal, MoltisTokens.Space.lg)
                            .padding(.vertical, MoltisTokens.Space.md)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.primary.opacity(0.06))
                    }
                }

                ForEach(Array(rows.enumerated()), id: \.offset) { rowIndex, row in
                    Divider()
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            inlineCell(cell)
                                .font(.caption)
                                .foregroundStyle(.primary)
                                .padding(.horizontal, MoltisTokens.Space.lg)
                                .padding(.vertical, MoltisTokens.Space.md)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(rowIndex.isMultiple(of: 2) ? Color.clear : Color.primary.opacity(0.03))
                        }
                    }
                }
            }
        }
        .background(
            Color(uiColor: .secondarySystemGroupedBackground),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                .stroke(Color.primary.opacity(0.10), lineWidth: 0.75)
        }
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous))
    }

    private func inlineCell(_ raw: String) -> Text {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
        if let attributed = try? AttributedString(markdown: raw, options: options) {
            return Text(attributed)
        }
        return Text(raw)
    }
}
