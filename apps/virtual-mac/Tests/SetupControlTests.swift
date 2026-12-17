import XCTest
@testable import MachineHost

final class SetupControlTests: XCTestCase {
    func testPreviewIsReadOnlyAndExpiresAtTakeover() throws {
        var control = GuestControl()
        let request = SessionCommand(session: "test", action: "preview", generation: control.generation, input: nil)
        try control.requirePreview(request)
        for action in ["agentTool", "observe", "agentInput", "humanInput"] {
            XCTAssertThrowsError(try control.requireRemoteAccess(action: action, operation: .frame))
        }
        try control.transfer(to: .human, expected: control.generation)
        XCTAssertThrowsError(try control.requirePreview(request))
        try control.openConsole(.control, media: false, expected: control.generation)
        let current = SessionCommand(session: "test", action: "preview", generation: control.generation, input: nil)
        XCTAssertThrowsError(try control.requirePreview(current))
        XCTAssertFalse(GuestInput.preview.op.changesGuest)
    }

    func testPrivateConsoleWithoutMediaStillRequiresCurrentHumanControl() throws {
        var control = GuestControl()
        let old = control.generation
        XCTAssertThrowsError(try control.openConsole(.control, media: false, expected: old))
        try control.transfer(to: .human, expected: old)
        let current = control.generation
        XCTAssertThrowsError(try control.openConsole(.setup, media: false, expected: current))
        XCTAssertThrowsError(try control.openConsole(.control, media: false, expected: old))
        try control.openConsole(.control, media: false, expected: current)
        XCTAssertThrowsError(try control.requireRemoteAccess(action: "observe", operation: .screenshot))
        XCTAssertThrowsError(try control.transfer(to: .agent, expected: control.generation))
        control.closeConsole()
        XCTAssertEqual(control.owner, .human)
        XCTAssertNotEqual(current, control.generation)
    }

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
            XCTAssertThrowsError(try control.openConsole(.setup, media: true, expected: generation))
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
        XCTAssertThrowsError(try control.openConsole(.setup, media: true, expected: agent))
        try control.transfer(to: .human, expected: agent)
        let takeover = control.generation
        XCTAssertThrowsError(try control.openConsole(.setup, media: true, expected: agent))
        try control.openConsole(.setup, media: true, expected: takeover)
        let setup = control.generation
        XCTAssertTrue(control.setupOpen)
        XCTAssertNotEqual(takeover, setup)
        XCTAssertThrowsError(try control.openConsole(.setup, media: true, expected: setup))
        XCTAssertThrowsError(try control.transfer(to: .agent, expected: setup))
        XCTAssertThrowsError(try control.transfer(to: .human, expected: setup))
        try control.requireRemoteAccess(action: "observe", operation: .hello)
        for action in ["observe", "humanInput", "agentInput", "agentTool"] {
            for op in [GuestInput.Operation.screenshot, .click, .key, .type] {
                XCTAssertThrowsError(try control.requireRemoteAccess(action: action, operation: op))
            }
        }

        control.closeConsole()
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
