import Foundation

// MARK: - Next-step suggestion model & parser

struct NextStepSuggestion: Identifiable, Equatable {
    let id: String
    let text: String

    init(text: String) {
        self.id = text
        self.text = text
    }
}

struct NextStepExtraction: Equatable {
    let cleanedText: String
    let suggestions: [NextStepSuggestion]
}

enum NextStepParser {
    static func extract(from raw: String) -> NextStepExtraction {
        let lines = raw.components(separatedBy: "\n")
        var keptLines: [String] = []
        var suggestions: [NextStepSuggestion] = []
        var seen: Set<String> = []
        var activeFence: MarkdownParser.FenceToken?

        for line in lines {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if let fence = MarkdownParser.parseFence(trimmed) {
                activeFence = updateFence(current: activeFence, incoming: fence)
                keptLines.append(line)
                continue
            }
            if activeFence == nil, let suggestion = parseNextLine(trimmed) {
                if seen.insert(suggestion).inserted {
                    suggestions.append(NextStepSuggestion(text: suggestion))
                }
                continue
            }
            keptLines.append(line)
        }

        while let last = keptLines.last,
              last.trimmingCharacters(in: .whitespaces).isEmpty,
              !suggestions.isEmpty {
            keptLines.removeLast()
        }

        return NextStepExtraction(
            cleanedText: keptLines.joined(separator: "\n"),
            suggestions: suggestions
        )
    }

    private static func updateFence(
        current: MarkdownParser.FenceToken?,
        incoming: MarkdownParser.FenceToken
    ) -> MarkdownParser.FenceToken? {
        guard let current else { return incoming }
        if incoming.marker == current.marker,
           incoming.length >= current.length,
           incoming.language == nil {
            return nil
        }
        return current
    }

    private static func parseNextLine(_ trimmed: String) -> String? {
        let lower = trimmed.lowercased()
        guard lower.hasPrefix("::next ") || lower.hasPrefix("::next:") else { return nil }
        let cleaned = trimmed.dropFirst(7).trimmingCharacters(in: .whitespacesAndNewlines)
        return cleaned.isEmpty ? nil : cleaned
    }
}

// MARK: - Markdown AST & block parser

struct NumberedListItem: Equatable {
    let number: Int
    let text: String
}

enum MarkdownBlock: Equatable {
    case heading(level: Int, text: String)
    case paragraph(text: String)
    case codeBlock(language: String?, code: String)
    case bulletList(items: [String])
    case numberedList(items: [NumberedListItem])
    case blockquote(lines: [String])
    case horizontalRule
    case table(headers: [String], rows: [[String]])
}

enum MarkdownParser {
    struct FenceToken {
        let marker: Character
        let length: Int
        let language: String?
    }

    static func parse(_ source: String) -> [MarkdownBlock] {
        let normalized = source.replacingOccurrences(of: "\r\n", with: "\n")
        let lines = normalized.components(separatedBy: "\n")
        var blocks: [MarkdownBlock] = []
        var idx = 0

        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty {
                idx += 1
                continue
            }
            let (block, nextIdx) = consumeNextBlock(lines: lines, start: idx, trimmed: trimmed)
            blocks.append(block)
            idx = nextIdx
        }

        return blocks
    }

    private static func consumeNextBlock(
        lines: [String],
        start: Int,
        trimmed: String
    ) -> (MarkdownBlock, Int) {
        if let fence = parseFence(trimmed) {
            return consumeCodeBlock(lines: lines, start: start, fence: fence)
        }
        if isHorizontalRule(trimmed) {
            return (.horizontalRule, start + 1)
        }
        if let heading = parseHeading(trimmed) {
            return (heading, start + 1)
        }
        if start + 1 < lines.count, isTableStart(header: trimmed, separator: lines[start + 1]) {
            return consumeTable(lines: lines, start: start)
        }
        if trimmed.hasPrefix(">") {
            return consumeBlockquote(lines: lines, start: start)
        }
        if parseBulletItem(trimmed) != nil {
            return consumeBulletList(lines: lines, start: start)
        }
        if parseNumberedItem(trimmed) != nil {
            return consumeNumberedList(lines: lines, start: start)
        }
        return consumeParagraph(lines: lines, start: start)
    }

    static func parseFence(_ trimmed: String) -> FenceToken? {
        guard let first = trimmed.first, first == "`" || first == "~" else { return nil }
        let count = trimmed.prefix(while: { $0 == first }).count
        guard count >= 3 else { return nil }
        let rest = trimmed.dropFirst(count).trimmingCharacters(in: .whitespaces)
        if first == "`", rest.contains("`") { return nil }
        let lang = rest.isEmpty ? nil : rest.components(separatedBy: .whitespaces).first
        return FenceToken(marker: first, length: count, language: lang)
    }

    private static func consumeCodeBlock(
        lines: [String], start: Int, fence: FenceToken
    ) -> (MarkdownBlock, Int) {
        var codeLines: [String] = []
        var idx = start + 1
        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            if let closing = parseFence(trimmed),
               closing.marker == fence.marker,
               closing.length >= fence.length,
               closing.language == nil {
                idx += 1
                break
            }
            codeLines.append(lines[idx])
            idx += 1
        }
        return (.codeBlock(language: fence.language, code: codeLines.joined(separator: "\n")), idx)
    }

    private static func parseHeading(_ trimmed: String) -> MarkdownBlock? {
        let hashes = trimmed.prefix(while: { $0 == "#" }).count
        guard (1...6).contains(hashes) else { return nil }
        let remainder = trimmed.dropFirst(hashes)
        guard remainder.first == " " else { return nil }
        let text = remainder.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return nil }
        return .heading(level: hashes, text: text)
    }

    private static func isHorizontalRule(_ trimmed: String) -> Bool {
        let compact = trimmed.filter { $0 != " " && $0 != "\t" }
        guard compact.count >= 3, let first = compact.first else { return false }
        guard first == "-" || first == "*" || first == "_" else { return false }
        return compact.allSatisfy { $0 == first }
    }

    private static func parseBulletItem(_ trimmed: String) -> String? {
        for prefix in ["- ", "* ", "+ "] where trimmed.hasPrefix(prefix) {
            return String(trimmed.dropFirst(2)).trimmingCharacters(in: .whitespaces)
        }
        return nil
    }

    private static func parseNumberedItem(_ trimmed: String) -> NumberedListItem? {
        let digits = trimmed.prefix(while: { $0.isNumber })
        guard !digits.isEmpty, let number = Int(digits) else { return nil }
        let rest = trimmed.dropFirst(digits.count)
        guard rest.hasPrefix(". ") || rest.hasPrefix(") ") else { return nil }
        let text = String(rest.dropFirst(2)).trimmingCharacters(in: .whitespaces)
        return NumberedListItem(number: number, text: text)
    }

    private static func consumeBlockquote(lines: [String], start: Int) -> (MarkdownBlock, Int) {
        var quoted: [String] = []
        var idx = start
        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            guard trimmed.hasPrefix(">") else { break }
            var content = trimmed.dropFirst(1)
            if content.first == " " { content = content.dropFirst(1) }
            quoted.append(String(content))
            idx += 1
        }
        return (.blockquote(lines: quoted), idx)
    }

    private static func consumeBulletList(lines: [String], start: Int) -> (MarkdownBlock, Int) {
        var items: [String] = []
        var idx = start
        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            guard let item = parseBulletItem(trimmed) else { break }
            items.append(item)
            idx += 1
        }
        return (.bulletList(items: items), idx)
    }

    private static func consumeNumberedList(lines: [String], start: Int) -> (MarkdownBlock, Int) {
        var items: [NumberedListItem] = []
        var idx = start
        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            guard let item = parseNumberedItem(trimmed) else { break }
            items.append(item)
            idx += 1
        }
        return (.numberedList(items: items), idx)
    }

    private static func isTableStart(header: String, separator: String) -> Bool {
        guard header.contains("|") else { return false }
        let headerCells = splitTableRow(header)
        guard !headerCells.isEmpty else { return false }
        let sepTrimmed = separator.trimmingCharacters(in: .whitespaces)
        guard sepTrimmed.contains("-") else { return false }
        let sepCells = splitTableRow(sepTrimmed)
        guard sepCells.count == headerCells.count else { return false }
        return sepCells.allSatisfy(isTableSeparatorCell)
    }

    private static func isTableSeparatorCell(_ cell: String) -> Bool {
        guard !cell.isEmpty else { return false }
        var body = Substring(cell)
        if body.first == ":" { body = body.dropFirst() }
        if body.last == ":" { body = body.dropLast() }
        return !body.isEmpty && body.allSatisfy { $0 == "-" }
    }

    private static func splitTableRow(_ line: String) -> [String] {
        var trimmed = line.trimmingCharacters(in: .whitespaces)
        if trimmed.hasPrefix("|") { trimmed.removeFirst() }
        if trimmed.hasSuffix("|") { trimmed.removeLast() }
        return trimmed.components(separatedBy: "|").map {
            $0.trimmingCharacters(in: .whitespaces)
        }
    }

    private static func consumeTable(lines: [String], start: Int) -> (MarkdownBlock, Int) {
        let headers = splitTableRow(lines[start])
        var rows: [[String]] = []
        var idx = start + 2
        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            guard !trimmed.isEmpty, trimmed.contains("|") else { break }
            var cells = splitTableRow(trimmed)
            if cells.count < headers.count {
                cells.append(contentsOf: Array(repeating: "", count: headers.count - cells.count))
            } else if cells.count > headers.count {
                cells = Array(cells.prefix(headers.count))
            }
            rows.append(cells)
            idx += 1
        }
        return (.table(headers: headers, rows: rows), idx)
    }

    private static func consumeParagraph(lines: [String], start: Int) -> (MarkdownBlock, Int) {
        var collected: [String] = []
        var idx = start
        while idx < lines.count {
            let trimmed = lines[idx].trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty { break }
            if idx > start, isBlockBoundary(lines: lines, index: idx, trimmed: trimmed) {
                break
            }
            collected.append(lines[idx])
            idx += 1
        }
        return (.paragraph(text: collected.joined(separator: "\n")), idx)
    }

    private static func isBlockBoundary(lines: [String], index: Int, trimmed: String) -> Bool {
        if parseFence(trimmed) != nil || isHorizontalRule(trimmed) || parseHeading(trimmed) != nil {
            return true
        }
        if trimmed.hasPrefix(">") || parseBulletItem(trimmed) != nil || parseNumberedItem(trimmed) != nil {
            return true
        }
        if index + 1 < lines.count, isTableStart(header: trimmed, separator: lines[index + 1]) {
            return true
        }
        return false
    }
}
