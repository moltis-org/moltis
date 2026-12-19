import Foundation

// MARK: - Composer tabs & choices

enum ComposerTab: String, CaseIterable, Identifiable {
    case commands = "Commands"
    case skills = "Skills"
    case shortcuts = "Shortcuts"

    var id: String { rawValue }
}

struct ComposerChoice: Identifiable, Equatable {
    let id: String
    let tab: ComposerTab
    let title: String
    let detail: String
    let insertText: String
    let icon: String
    let executesImmediately: Bool

    init(
        id: String,
        tab: ComposerTab,
        title: String,
        detail: String,
        insertText: String? = nil,
        icon: String,
        executesImmediately: Bool = false
    ) {
        self.id = id
        self.tab = tab
        self.title = title
        self.detail = detail
        self.insertText = insertText ?? title
        self.icon = icon
        self.executesImmediately = executesImmediately
    }

    func matches(query: String, inline: Bool) -> Bool {
        let cleaned = query
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let normalized = inline && cleaned.hasPrefix("/")
            ? String(cleaned.dropFirst())
            : cleaned
        guard !normalized.isEmpty else { return true }

        let titleLower = title.lowercased()
        let bareTitle = titleLower.hasPrefix("/") ? String(titleLower.dropFirst()) : titleLower
        if bareTitle.contains(normalized) || titleLower.contains(normalized) {
            return true
        }
        return detail.lowercased().contains(normalized)
    }

    static let builtInCommands: [ComposerChoice] = [
        ComposerChoice(
            id: "cmd.compact",
            tab: .commands,
            title: "/compact",
            detail: "Compact conversation context to save tokens",
            icon: "arrow.down.right.and.arrow.up.left",
            executesImmediately: true
        ),
        ComposerChoice(
            id: "cmd.clear",
            tab: .commands,
            title: "/clear",
            detail: "Clear messages in this session",
            icon: "trash",
            executesImmediately: true
        ),
        ComposerChoice(
            id: "cmd.brief",
            tab: .commands,
            title: "/brief",
            detail: "Ask for a concise summary and next-step brief",
            insertText: "Give me a concise status brief of our conversation and the key next steps.",
            icon: "doc.text.magnifyingglass",
            executesImmediately: true
        ),
        ComposerChoice(
            id: "cmd.new",
            tab: .commands,
            title: "/new",
            detail: "Start a fresh conversation session",
            icon: "plus.bubble",
            executesImmediately: true
        )
    ]

    static let builtInShortcuts: [ComposerChoice] = [
        ComposerChoice(
            id: "shortcut.summarize",
            tab: .shortcuts,
            title: "Summarize",
            detail: "Summarize the key points above in 3 bullets.",
            insertText: "Summarize the key points above in 3 concise bullets.",
            icon: "list.bullet"
        ),
        ComposerChoice(
            id: "shortcut.explain",
            tab: .shortcuts,
            title: "Explain step by step",
            detail: "Walk through how this works clearly.",
            insertText: "Explain how this works step by step.",
            icon: "lightbulb"
        ),
        ComposerChoice(
            id: "shortcut.fix",
            tab: .shortcuts,
            title: "Fix & verify",
            detail: "Fix the issue and verify with targeted tests.",
            insertText: "Fix the issue and verify with targeted tests.",
            icon: "wrench.and.screwdriver"
        ),
        ComposerChoice(
            id: "shortcut.continue",
            tab: .shortcuts,
            title: "Continue",
            detail: "Proceed with the next step.",
            insertText: "Continue with the next step.",
            icon: "arrow.right.circle"
        )
    ]

    static func allChoices(skills: [ComposerChoice]) -> [ComposerChoice] {
        builtInCommands + skills + builtInShortcuts
    }

    static func from(skills: [SkillSummary]) -> [ComposerChoice] {
        skills.filter(\.eligible).map { skill in
            let slashName = skill.name.hasPrefix("/") ? skill.name : "/\(skill.name)"
            return ComposerChoice(
                id: "skill.\(skill.id)",
                tab: .skills,
                title: slashName,
                detail: skill.description,
                insertText: "\(slashName) ",
                icon: "puzzlepiece.extension",
                executesImmediately: false
            )
        }
    }

    static func filterInlineSlash(draft: String, choices: [ComposerChoice]) -> [ComposerChoice] {
        guard draft.hasPrefix("/"),
              !draft.contains("\n"),
              !draft.dropFirst().contains(" ") else {
            return []
        }
        let query = String(draft.dropFirst())
        return choices.filter { choice in
            if query.isEmpty {
                return choice.tab == .commands || choice.tab == .skills
            }
            return choice.matches(query: query, inline: true)
        }
    }
}

// MARK: - Composer palette actions

enum ComposerPaletteAction {
    case photos
    case camera
    case files
    case paste
    case pick(ComposerChoice)
}
