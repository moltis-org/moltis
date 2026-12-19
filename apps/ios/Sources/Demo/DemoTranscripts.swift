import Foundation

extension DemoFixtures {
    static func makeTranscripts(now: Date = Date()) -> [String: [ChatMessage]] {
        let searchTool = ToolCallInfo(
            id: "demo-tool-1",
            name: "memory_search",
            displayLabel: "Searching memory",
            icon: "brain.head.profile",
            startedAt: now.addingTimeInterval(-135),
            endedAt: now.addingTimeInterval(-133)
        )
        let buildTool = ToolCallInfo(
            id: "demo-tool-2",
            name: "bash",
            displayLabel: "Running: just ios-tools-test",
            icon: "terminal",
            startedAt: now.addingTimeInterval(-3_620),
            endedAt: now.addingTimeInterval(-3_614)
        )

        return [
            "main": makeWelcomeTranscript(now: now, tool: searchTool),
            "cron:morning-brief": makeMorningBriefTranscript(now: now),
            "demo:ios-release": makeReleaseTranscript(now: now, tool: buildTool),
            "demo:tokyo-trip": makeTokyoTranscript(now: now),
            "demo:home-server": makeHomelabTranscript(now: now)
        ]
    }

    private static func makeWelcomeTranscript(now: Date, tool: ToolCallInfo) -> [ChatMessage] {
        [
            ChatMessage(
                role: .user,
                text: "What can I try here in Demo Mode?",
                createdAt: now.addingTimeInterval(-180)
            ),
            ChatMessage(
                role: .assistant,
                text: """
                Welcome to **Moltis Demo Mode**! Everything here runs locally with \
                sample data — nothing is sent over the network.

                Here are a few things you can explore right now:
                - **Chat:** Send any message below to see simulated streaming replies.
                - **Home & Spaces:** Browse projects, checklists, and your Morning Brief.
                - **Routines:** Toggle cron jobs or approve the sample channel request.
                - **Account:** Tap the avatar above to inspect models, usage, and `SOUL.md`.

                When you're ready for your own assistant, tap **Connect** in the bar above.
                """,
                createdAt: now.addingTimeInterval(-120),
                provider: "Anthropic",
                model: defaultModelId,
                inputTokens: 420,
                outputTokens: 168,
                durationMs: 920,
                toolCalls: [tool]
            )
        ]
    }

    private static func makeMorningBriefTranscript(now: Date) -> [ChatMessage] {
        [
            ChatMessage(
                role: .assistant,
                text: """
                ### Morning Brief

                - **Pull Requests:** 3 merged overnight, 0 failing CI checks.
                - **Calendar:** Design review at 10:30 AM · Lunch at 12:30 PM.
                - **Infrastructure:** Local gateway healthy, TLS certs valid for 84 days.
                """,
                createdAt: now.addingTimeInterval(-1_500),
                provider: "Anthropic",
                model: defaultModelId,
                inputTokens: 610,
                outputTokens: 94,
                durationMs: 740
            )
        ]
    }

    private static func makeReleaseTranscript(now: Date, tool: ToolCallInfo) -> [ChatMessage] {
        [
            ChatMessage(
                role: .user,
                text: "Did the TestFlight build pass all packaging checks?",
                createdAt: now.addingTimeInterval(-3_640)
            ),
            ChatMessage(
                role: .assistant,
                text: """
                Yes — **build `202612190801`** passed validation cleanly:

                ```text
                SwiftLint: 0 violations
                iOS tools tests: 77 / 77 passed
                App Store Connect: VALID
                ```

                Ready for internal testers on TestFlight.
                """,
                createdAt: now.addingTimeInterval(-3_600),
                provider: "Anthropic",
                model: defaultModelId,
                inputTokens: 530,
                outputTokens: 112,
                durationMs: 1_140,
                toolCalls: [tool]
            )
        ]
    }

    private static func makeTokyoTranscript(now: Date) -> [ChatMessage] {
        [
            ChatMessage(
                role: .user,
                text: "Suggest a relaxed day around Shimokitazawa and Shibuya.",
                createdAt: now.addingTimeInterval(-10_900)
            ),
            ChatMessage(
                role: .assistant,
                text: """
                Here's a low-rush loop for Tokyo:

                1. **Morning:** Pour-over coffee in Shimokitazawa + vintage vinyl.
                2. **Lunch:** Soup curry near the south exit.
                3. **Late Afternoon:** Walk Yoyogi Park toward Shibuya Sky for sunset.
                4. **Evening:** Izakaya counter seats in Nonbei Yokocho.
                """,
                createdAt: now.addingTimeInterval(-10_800),
                provider: "OpenAI",
                model: "gpt-5.4",
                inputTokens: 380,
                outputTokens: 96,
                durationMs: 880
            )
        ]
    }

    private static func makeHomelabTranscript(now: Date) -> [ChatMessage] {
        [
            ChatMessage(
                role: .user,
                text: "How are the sandbox containers looking?",
                createdAt: now.addingTimeInterval(-28_900)
            ),
            ChatMessage(
                role: .assistant,
                text: "All **3 Docker sandboxes** are running cleanly: CPU at `4%`, "
                    + "memory `1.2 GB / 8 GB`, and last night's encrypted backup succeeded.",
                createdAt: now.addingTimeInterval(-28_800),
                provider: "Google",
                model: "gemini-2.5-pro",
                inputTokens: 290,
                outputTokens: 58,
                durationMs: 610
            )
        ]
    }
}

enum DemoReplyGenerator {
    static func reply(for prompt: String, modelName: String) -> String {
        let lower = prompt.lowercased()
        if lower.contains("code") || lower.contains("swift") || lower.contains("rust") {
            return """
            In **Demo Mode** (`\(modelName)`), I'm replying locally without calling a live model.

            Once connected to your Moltis gateway, I can read repositories, run sandboxed \
            commands, and stream real diffs like:

            ```swift
            print("Hello from your private Moltis gateway")
            ```
            """
        }
        if lower.contains("routine") || lower.contains("cron") || lower.contains("schedule") {
            return """
            You can test scheduled routines in the **Routines** tab — try toggling a cron \
            job or tapping **Run** to see updates live.

            _(Simulated reply in Demo Mode · nothing was sent.)_
            """
        }
        return """
        Got your message: **"\(prompt)"**

        This is a simulated reply in **Demo Mode** (`\(modelName)`). Nothing was sent \
        over the network — tap **Connect** in the bar above whenever you're ready to pair \
        a real gateway.
        """
    }
}
