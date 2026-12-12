import XCTest
@testable import VirtualMac

final class SetupControlTests: XCTestCase {
    func testUnacknowledgedInputRequiresRestartButAllowsObservation() throws {
        for operation in [GuestInput.Operation.click, .key, .type] {
            var control = GuestControl()
            try control.transfer(to: .human, expected: control.generation)
            let generation = control.generation
            control.recordExchangeFailure(operation: operation, sent: false)
            control.recordExchangeFailure(operation: .screenshot, sent: true)
            control.recordExchangeFailure(operation: .hello, sent: true)
            XCTAssertFalse(control.inputUncertain)
            control.recordExchangeFailure(operation: operation, sent: true)
            control.recordExchangeFailure(operation: .hello, sent: false)
            XCTAssertTrue(control.inputUncertain)
            XCTAssertThrowsError(try control.openSetup(expected: generation))
            XCTAssertThrowsError(try control.transfer(to: .agent, expected: generation))
            for action in ["humanInput", "agentInput", "agentTool"] {
                XCTAssertThrowsError(try control.requireRemoteAccess(action: action, operation: operation))
            }
            try control.requireRemoteAccess(action: "observe", operation: .screenshot)
            XCTAssertEqual(control.generation, generation)
            XCTAssertEqual(control.owner, .human)
            let restarted = GuestControl()
            XCTAssertFalse(restarted.inputUncertain)
            XCTAssertNotEqual(restarted.generation, generation)
        }
    }

    func testSetupRequiresTakeoverAndInvalidatesQueuedTransfers() throws {
        var control = GuestControl()
        let agent = control.generation
        XCTAssertThrowsError(try control.openSetup(expected: agent))
        try control.transfer(to: .human, expected: agent)
        let takeover = control.generation
        XCTAssertThrowsError(try control.openSetup(expected: agent))
        try control.openSetup(expected: takeover)
        let setup = control.generation
        XCTAssertTrue(control.setupOpen)
        XCTAssertNotEqual(takeover, setup)
        XCTAssertThrowsError(try control.openSetup(expected: setup))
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
