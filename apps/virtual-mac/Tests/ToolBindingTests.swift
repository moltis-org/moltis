import XCTest
@testable import MachineHost

final class ToolBindingTests: XCTestCase {
    func testQueuedInputsAndObservationsExpire() throws {
        let current = ToolBinding(supervisorID: UUID(), bootID: UUID(), leaseID: UUID(), generation: UUID())
        for op in ["hello", "screenshot", "click", "type", "key"] {
            let wire = """
            {"session":"one","action":"agentTool","input":{"op":"\(op)"},"binding":{
              "supervisorID":"\(current.supervisorID)","bootID":"\(current.bootID)",
              "leaseID":"\(current.leaseID)","generation":"\(current.generation)"}}
            """
            var request = try JSONDecoder().decode(SessionCommand.self, from: Data(wire.utf8))
            XCTAssertTrue(current.permits(request, owner: .agent, uncertain: false))
            XCTAssertFalse(current.permits(request, owner: .human, uncertain: false))
            XCTAssertFalse(current.permits(request, owner: .agent, uncertain: true))
            // Returning control to the agent must not resurrect queued calls.
            for next in [
                ToolBinding(supervisorID: current.supervisorID, bootID: current.bootID, leaseID: current.leaseID, generation: UUID()),
                ToolBinding(supervisorID: UUID(), bootID: current.bootID, leaseID: current.leaseID, generation: current.generation),
                ToolBinding(supervisorID: current.supervisorID, bootID: UUID(), leaseID: current.leaseID, generation: current.generation),
                ToolBinding(supervisorID: current.supervisorID, bootID: current.bootID, leaseID: UUID(), generation: current.generation)
            ] {
                XCTAssertFalse(next.permits(request, owner: .agent, uncertain: false))
            }
            request.binding = nil
            XCTAssertFalse(current.permits(request, owner: .agent, uncertain: false))
        }
    }
}
