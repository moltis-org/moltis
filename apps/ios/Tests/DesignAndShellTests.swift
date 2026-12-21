@testable import Moltis
import SwiftUI
import XCTest

@MainActor
final class DesignAndShellTests: XCTestCase {
    // MARK: - Token determinism

    func testSpaceTintIsCaseInsensitiveAndDeterministic() {
        let lower = MoltisTokens.spaceTint(for: "backend")
        let upper = MoltisTokens.spaceTint(for: "BACKEND")
        let mixed = MoltisTokens.spaceTint(for: "BackEnd")

        XCTAssertEqual(lower, upper)
        XCTAssertEqual(lower, mixed)
        XCTAssertEqual(MoltisTokens.spacePalette.count, 8)
    }

    func testSessionStatusUnreadRailSemantics() {
        XCTAssertEqual(MoltisSessionStatus.blocked.unreadRail(unread: false), .blocked)
        XCTAssertEqual(MoltisSessionStatus.working.unreadRail(unread: false), .working)
        XCTAssertEqual(MoltisSessionStatus.done.unreadRail(unread: true), .done)
        XCTAssertNil(MoltisSessionStatus.done.unreadRail(unread: false))
        XCTAssertEqual(MoltisSessionStatus.idle.unreadRail(unread: true), .done)
        XCTAssertNil(MoltisSessionStatus.idle.unreadRail(unread: false))
    }

    func testGatewayConnectionDotStateMapping() {
        XCTAssertEqual(GatewayConnectionDotState.from(.connected), .connected)
        XCTAssertEqual(GatewayConnectionDotState.from(.connecting), .connecting)
        XCTAssertEqual(GatewayConnectionDotState.from(.reconnecting(attempt: 2, nextRetryIn: 3)), .connecting)
        XCTAssertEqual(GatewayConnectionDotState.from(.disconnected), .attention)
        XCTAssertEqual(GatewayConnectionDotState.from(.revoked), .attention)
        XCTAssertEqual(GatewayConnectionDotState.from(.error("boom")), .attention)
    }

    // MARK: - Home inbox sorting & filtering

    func testPrioritySortOrdersBlockedThenWorkingThenPinnedThenUnreadThenRecent() {
        let now = Date()
        let blocked = ChatSession(key: "s:blocked", title: "Blocked", updatedAt: now.addingTimeInterval(-600))
        let working = ChatSession(key: "s:working", title: "Working", updatedAt: now.addingTimeInterval(-500))
        let pinned = ChatSession(
            key: "s:pinned",
            title: "Pinned",
            updatedAt: now.addingTimeInterval(-400),
            pinned: true
        )
        let unread = ChatSession(
            key: "s:unread",
            title: "Unread",
            updatedAt: now.addingTimeInterval(-300),
            unreadCount: 2
        )
        let older = ChatSession(key: "s:older", title: "Older", updatedAt: now.addingTimeInterval(-200))
        let newer = ChatSession(key: "s:newer", title: "Newer", updatedAt: now.addingTimeInterval(-100))
        let archived = ChatSession(key: "s:archived", title: "Archived", updatedAt: now, archived: true)

        let filter = HomeInboxFilter(sort: .priority, unreadOnly: false)
        let ordered = filter.apply(
            to: [older, archived, newer, unread, pinned, working, blocked],
            activeStreamingKey: working.key,
            pendingApprovalKeys: [blocked.key]
        )

        XCTAssertEqual(
            ordered.map(\.key),
            ["s:blocked", "s:working", "s:pinned", "s:unread", "s:newer", "s:older"]
        )
    }

    func testUnreadOnlyFilterKeepsUnreadStreamingAndBlocked() {
        let now = Date()
        let blocked = ChatSession(key: "s:blocked", title: "Blocked", updatedAt: now)
        let working = ChatSession(key: "s:working", title: "Working", updatedAt: now)
        let unread = ChatSession(key: "s:unread", title: "Unread", updatedAt: now, unreadCount: 1)
        let idle = ChatSession(key: "s:idle", title: "Idle", updatedAt: now, unreadCount: 0)

        let filter = HomeInboxFilter(sort: .recent, unreadOnly: true)
        let result = filter.apply(
            to: [idle, unread, working, blocked],
            activeStreamingKey: working.key,
            pendingApprovalKeys: [blocked.key]
        )

        XCTAssertEqual(Set(result.map(\.key)), ["s:blocked", "s:working", "s:unread"])
    }

    func testNameSortAndProjectFiltering() {
        let now = Date()
        let alpha = ChatSession(key: "s:1", title: "Alpha", updatedAt: now, projectId: "p1")
        let beta = ChatSession(key: "s:2", title: "Beta", updatedAt: now, projectId: "p2")
        let gamma = ChatSession(key: "s:3", title: "Gamma", updatedAt: now, projectId: "p1")

        let filter = HomeInboxFilter(sort: .name, unreadOnly: false, projectId: "p1")
        let result = filter.apply(
            to: [gamma, beta, alpha],
            activeStreamingKey: nil,
            pendingApprovalKeys: []
        )

        XCTAssertEqual(result.map(\.title), ["Alpha", "Gamma"])
    }

    func testDeriveRecapBriefPrefersRecentCronSession() {
        let now = Date()
        let cron = ChatSession(
            key: "cron:morning-digest",
            title: "Morning Brief",
            preview: "3 PRs merged overnight.",
            updatedAt: now.addingTimeInterval(-1800)
        )
        let regular = ChatSession(key: "main", title: "Main", updatedAt: now)

        let brief = HomeInboxFilter.deriveRecapBrief(from: [regular, cron], now: now)
        XCTAssertEqual(brief?.title, "Morning Brief")
        XCTAssertEqual(brief?.sessionKey, "cron:morning-digest")
        XCTAssertEqual(brief?.summary, "3 PRs merged overnight.")
    }

    func testUnifiedSearchMatcherFiltersSessionsSpacesAndRoutines() {
        let sessions = [
            ChatSession(key: "s:1", title: "Deploy gateway", preview: "Caddy TLS ready", model: "claude-sonnet"),
            ChatSession(key: "s:2", title: "Grocery list", preview: "Milk and eggs"),
            ChatSession(key: "s:3", title: "Old Deploy", archived: true)
        ]
        let matchedSessions = UnifiedSearchMatcher.filterSessions(sessions, query: "deploy")
        XCTAssertEqual(matchedSessions.map(\.key), ["s:1"])

        let spaces = [
            SearchableSpace(id: "p1", name: "Infra", sessionCount: 3),
            SearchableSpace(id: "p2", name: "Personal", sessionCount: 1)
        ]
        XCTAssertEqual(UnifiedSearchMatcher.filterSpaces(spaces, query: "inf").map(\.id), ["p1"])

        let routines = [
            SearchableRoutine(id: "r1", name: "Morning Brief", subtitle: "Daily 8:00 AM", symbol: "sun.max"),
            SearchableRoutine(id: "r2", name: "Disk Cleanup", subtitle: "Weekly", symbol: "trash")
        ]
        XCTAssertEqual(UnifiedSearchMatcher.filterRoutines(routines, query: "daily").map(\.id), ["r1"])
    }

    func testUnifiedSearchMatcherIgnoresStaleRemoteResults() {
        let local = [
            ChatSession(key: "s:alpha", title: "Alpha Deploy"),
            ChatSession(key: "s:beta", title: "Beta Release")
        ]
        let remoteForAlpha = RemoteSearchResult(
            query: "alpha",
            sessions: [
                ChatSession(key: "s:remote-alpha", title: "Remote Alpha"),
                ChatSession(key: "s:remote-archived", title: "Old Alpha", archived: true)
            ]
        )

        // Matching query uses non-archived remote results.
        let matched = UnifiedSearchMatcher.resolveSessions(local: local, remote: remoteForAlpha, query: " alpha ")
        XCTAssertEqual(matched.map(\.key), ["s:remote-alpha"])

        // Different query ignores stale remote results and filters locally instead.
        let stale = UnifiedSearchMatcher.resolveSessions(local: local, remote: remoteForAlpha, query: "beta")
        XCTAssertEqual(stale.map(\.key), ["s:beta"])

        // Empty query ignores remote results and returns non-archived local sessions.
        let cleared = UnifiedSearchMatcher.resolveSessions(local: local, remote: remoteForAlpha, query: "   ")
        XCTAssertEqual(cleared.map(\.key), ["s:alpha", "s:beta"])
    }

    // MARK: - AppLockManager state & privacy

    func testAppLockManagerLifecycleAndPersistence() async throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        var authShouldSucceed = true
        let manager = AppLockManager(defaults: defaults) { _ in authShouldSucceed }

        XCTAssertFalse(manager.isEnabled)
        XCTAssertFalse(manager.isLocked)
        XCTAssertFalse(manager.hidesNames)
        XCTAssertEqual(manager.displayText("Secret Chat"), "Secret Chat")

        manager.hidesNames = true
        XCTAssertTrue(manager.shouldRedactContent)
        XCTAssertEqual(manager.displayText("Secret Chat"), "Private conversation")

        manager.isEnabled = true
        manager.handleScenePhase(.background)
        XCTAssertTrue(manager.isLocked)

        authShouldSucceed = false
        let failedUnlock = await manager.unlock()
        XCTAssertFalse(failedUnlock)
        XCTAssertTrue(manager.isLocked)
        XCTAssertNotNil(manager.lastError)

        authShouldSucceed = true
        let succeededUnlock = await manager.unlock()
        XCTAssertTrue(succeededUnlock)
        XCTAssertFalse(manager.isLocked)
        XCTAssertNil(manager.lastError)

        // Persisted state reloads locked when enabled
        let reloaded = AppLockManager(defaults: defaults) { _ in true }
        XCTAssertTrue(reloaded.isEnabled)
        XCTAssertTrue(reloaded.isLocked)
        XCTAssertTrue(reloaded.hidesNames)

        reloaded.isEnabled = false
        XCTAssertFalse(reloaded.isLocked)
    }

    func testAccountUsageSummaryFormatting() {
        let small = AccountUsageSummary(
            inputTokens: 300,
            outputTokens: 200,
            estimatedCostUSD: 0.04,
            periodLabel: "Today"
        )
        XCTAssertEqual(small.formattedTokens, "500 tokens")
        XCTAssertEqual(small.formattedCost, "$0.04")

        let thousands = AccountUsageSummary(
            inputTokens: 12_000,
            outputTokens: 3_500,
            estimatedCostUSD: 1.25,
            periodLabel: "This week"
        )
        XCTAssertEqual(thousands.formattedTokens, "15.5K tokens")
        XCTAssertEqual(thousands.formattedCost, "$1.25")
    }
}
