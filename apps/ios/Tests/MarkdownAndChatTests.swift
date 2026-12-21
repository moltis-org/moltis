@testable import Moltis
import XCTest

final class MarkdownAndChatTests: XCTestCase {
    // MARK: - Markdown block parser

    func testParsesHeadingsParagraphsAndHorizontalRules() {
        let source = """
        # Top Title
        ## Section Two
        ### Subheading

        First paragraph line one
        line two with **bold** and `code`.

        ---

        Closing paragraph.
        """
        let blocks = MarkdownParser.parse(source)
        XCTAssertEqual(blocks, [
            .heading(level: 1, text: "Top Title"),
            .heading(level: 2, text: "Section Two"),
            .heading(level: 3, text: "Subheading"),
            .paragraph(text: "First paragraph line one\nline two with **bold** and `code`."),
            .horizontalRule,
            .paragraph(text: "Closing paragraph.")
        ])
    }

    func testParsesFencedCodeBlocksWithLanguageAndStreamingUnclosedFence() {
        let closed = """
        Here is Swift:

        ```swift
        struct Greeter {
            func hello() -> String { "hi" }
        }
        ```

        Done.
        """
        let blocks = MarkdownParser.parse(closed)
        XCTAssertEqual(blocks, [
            .paragraph(text: "Here is Swift:"),
            .codeBlock(
                language: "swift",
                code: "struct Greeter {\n    func hello() -> String { \"hi\" }\n}"
            ),
            .paragraph(text: "Done.")
        ])

        let streaming = "```bash\necho hello\nls -la"
        let partialBlocks = MarkdownParser.parse(streaming)
        XCTAssertEqual(partialBlocks, [
            .codeBlock(language: "bash", code: "echo hello\nls -la")
        ])
    }

    func testParsesBulletNumberedListsAndBlockquotes() {
        let source = """
        - First bullet
        * Second bullet
        + Third bullet

        1. Step one
        2. Step two

        > Quoted line one
        > Quoted line two
        """
        let blocks = MarkdownParser.parse(source)
        XCTAssertEqual(blocks, [
            .bulletList(items: ["First bullet", "Second bullet", "Third bullet"]),
            .numberedList(items: [
                NumberedListItem(number: 1, text: "Step one"),
                NumberedListItem(number: 2, text: "Step two")
            ]),
            .blockquote(lines: ["Quoted line one", "Quoted line two"])
        ])
    }

    func testParsesCompactMarkdownTable() {
        let source = """
        | Model | Speed | Notes |
        | :--- | ---: | :---: |
        | Claude | 48 tok/s | Fast |
        | GPT-5 | 35 tok/s |
        """
        let blocks = MarkdownParser.parse(source)
        XCTAssertEqual(blocks, [
            .table(
                headers: ["Model", "Speed", "Notes"],
                rows: [
                    ["Claude", "48 tok/s", "Fast"],
                    ["GPT-5", "35 tok/s", ""]
                ]
            )
        ])
    }

    // MARK: - Next-step (::next) extraction

    func testExtractsNextStepSuggestionsAndPreservesCodeFences() {
        let raw = """
        Deployment is ready.

        ```text
        ::next this stays inside code
        ```

        ::next Run the smoke test suite
        ::next: Inspect server logs
        ::next Run the smoke test suite
        """
        let result = NextStepParser.extract(from: raw)
        XCTAssertEqual(result.suggestions.map(\.text), [
            "Run the smoke test suite",
            "Inspect server logs"
        ])
        XCTAssertTrue(result.cleanedText.contains("::next this stays inside code"))
        XCTAssertFalse(result.cleanedText.contains("Run the smoke test suite"))
        XCTAssertFalse(result.cleanedText.contains("Inspect server logs"))
    }

    func testNextStepExtractionLeavesNormalTextUntouched() {
        let raw = "Plain answer without directives."
        let result = NextStepParser.extract(from: raw)
        XCTAssertEqual(result.cleanedText, raw)
        XCTAssertTrue(result.suggestions.isEmpty)
    }

    // MARK: - Inline slash command & skill filtering

    func testInlineSlashFilteringMatchesBuiltInCommandsAndEligibleSkills() {
        let skills = ComposerChoice.from(skills: [
            SkillSummary(
                id: "web",
                name: "web_research",
                description: "Search and summarize web pages",
                eligible: true,
                isProtected: false
            ),
            SkillSummary(
                id: "disabled",
                name: "hidden_skill",
                description: "Not eligible",
                eligible: false,
                isProtected: false
            )
        ])
        let all = ComposerChoice.allChoices(skills: skills)

        let bareSlash = ComposerChoice.filterInlineSlash(draft: "/", choices: all)
        XCTAssertTrue(bareSlash.contains { $0.title == "/compact" })
        XCTAssertTrue(bareSlash.contains { $0.title == "/clear" })
        XCTAssertTrue(bareSlash.contains { $0.title == "/brief" })
        XCTAssertTrue(bareSlash.contains { $0.title == "/new" })
        XCTAssertTrue(bareSlash.contains { $0.title == "/web_research" })
        XCTAssertFalse(bareSlash.contains { $0.title == "/hidden_skill" })

        let compactMatch = ComposerChoice.filterInlineSlash(draft: "/comp", choices: all)
        XCTAssertEqual(compactMatch.map(\.title), ["/compact"])

        let skillMatch = ComposerChoice.filterInlineSlash(draft: "/web", choices: all)
        XCTAssertEqual(skillMatch.map(\.title), ["/web_research"])

        XCTAssertTrue(ComposerChoice.filterInlineSlash(draft: "hello", choices: all).isEmpty)
        XCTAssertTrue(ComposerChoice.filterInlineSlash(draft: "/brief with args", choices: all).isEmpty)
    }

    // MARK: - Tool call timeline & TurnCompletion helpers

    func testToolCallTimelineSummaryAndFormatting() {
        let start = Date(timeIntervalSince1970: 1_000)
        let first = ToolCallInfo(
            id: "t1",
            name: "web_fetch",
            displayLabel: "Browsing...",
            icon: "globe",
            startedAt: start,
            endedAt: start.addingTimeInterval(1.4)
        )
        let second = ToolCallInfo(
            id: "t2",
            name: "bash",
            displayLabel: "Running: ls",
            icon: "terminal",
            startedAt: start,
            endedAt: start.addingTimeInterval(0.3)
        )
        let summary = ToolCallTimeline.summaryLabel(
            toolCalls: [first, second],
            hasThinking: false,
            isStreaming: false
        )
        XCTAssertEqual(summary, "Used web_fetch, bash \u{00B7} 2 steps")
        XCTAssertEqual(ToolCallTimeline.formattedDuration(for: first), "1.4s")

        let activeTool = ToolCallInfo(
            id: "t3",
            name: "grep",
            displayLabel: "Searching: foo",
            icon: "magnifyingglass",
            startedAt: start,
            endedAt: nil
        )
        let activeSummary = ToolCallTimeline.summaryLabel(
            toolCalls: [first, activeTool],
            hasThinking: true,
            isStreaming: true
        )
        XCTAssertEqual(activeSummary, "Running grep \u{00B7} 2 steps")
        XCTAssertEqual(ToolCallTimeline.formattedDuration(for: activeTool), "Running")
    }

    @MainActor
    func testChatStoreRecordsTurnToolCallsAndThinkingOnAssistantMessage() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let toolStartEvent = #"{"sessionKey":"main","state":"tool_call_start","runId":"r1","#
            + #""toolCallId":"c1","name":"bash","input":{"command":"ls"}}"#
        let finalEvent = #"{"sessionKey":"main","state":"final","runId":"r1","#
            + #""text":"Here are the files.","durationMs":4200,"inputTokens":120,"#
            + #""outputTokens":40,"model":"claude","provider":"anthropic"}"#
        let events = [
            #"{"sessionKey":"main","state":"thinking","runId":"r1"}"#,
            #"{"sessionKey":"main","state":"thinking_text","runId":"r1","text":"Checking repo files"}"#,
            toolStartEvent,
            #"{"sessionKey":"main","state":"tool_call_end","runId":"r1","toolCallId":"c1"}"#,
            #"{"sessionKey":"main","state":"delta","runId":"r1","text":"Here are the files."}"#,
            finalEvent
        ]
        for json in events {
            chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(json.utf8)))
        }
        let assistant = try XCTUnwrap(chat.messages.last)
        XCTAssertEqual(assistant.role, .assistant)
        XCTAssertEqual(assistant.thinkingText, "Checking repo files")
        XCTAssertEqual(assistant.toolCalls.count, 1)
        XCTAssertEqual(assistant.toolCalls.first?.name, "bash")
        XCTAssertNotNil(assistant.toolCalls.first?.endedAt)
        XCTAssertTrue(chat.activeToolCalls.isEmpty)
        XCTAssertEqual(TurnCompletionView.formatDuration(ms: 4200), "4.2s")
    }

    func testCommandRiskClassification() {
        XCTAssertEqual(CommandRiskLevel.classify("rm -rf /tmp/build"), .high)
        XCTAssertEqual(CommandRiskLevel.classify("git reset --hard HEAD"), .elevated)
        XCTAssertEqual(CommandRiskLevel.classify("ls -la"), .standard)
    }
}
