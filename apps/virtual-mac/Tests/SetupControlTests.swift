import XCTest
@testable import VirtualMac

final class SetupControlTests: XCTestCase {
    func testSetupRequiresTakeoverAndInvalidatesQueuedTransfers() throws {
        var control = GuestControl()
        let agent = control.generation
        XCTAssertThrowsError(try control.openSetup(expected: agent, uncertain: false))
        try control.transfer(to: .human, expected: agent)
        let takeover = control.generation
        XCTAssertThrowsError(try control.openSetup(expected: agent, uncertain: false))
        XCTAssertThrowsError(try control.openSetup(expected: takeover, uncertain: true))
        try control.openSetup(expected: takeover, uncertain: false)
        let setup = control.generation
        XCTAssertTrue(control.setupOpen)
        XCTAssertNotEqual(takeover, setup)
        XCTAssertThrowsError(try control.openSetup(expected: setup, uncertain: false))
        XCTAssertThrowsError(try control.transfer(to: .agent, expected: setup))
        XCTAssertThrowsError(try control.transfer(to: .human, expected: setup))
        try control.requireRemoteAccess(action: "observe", operation: .hello)
        for action in ["observe", "humanInput", "agentInput", "agentTool"] {
            for op in [GuestInput.Operation.screenshot, .click, .key, .type] {
                XCTAssertThrowsError(try control.requireRemoteAccess(action: action, operation: op))
            }
        }

        control.closeSetup()
        XCTAssertEqual(control.owner, .human)
        XCTAssertFalse(control.setupOpen)
        XCTAssertNotEqual(control.generation, setup)
        try control.requireRemoteAccess(action: "observe", operation: .screenshot)
        for stale in [agent, takeover, setup] {
            XCTAssertThrowsError(try control.transfer(to: .agent, expected: stale))
        }
        try control.transfer(to: .agent, expected: control.generation)
        XCTAssertEqual(control.owner, .agent)
    }
}
