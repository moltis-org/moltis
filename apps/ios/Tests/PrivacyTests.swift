@testable import Moltis
import XCTest

final class PrivacyTests: XCTestCase {
    func testActivityEncodesOnlyFixedProgressAndTiming() throws {
        let attributes = try JSONEncoder().encode(MoltisActivityAttributes())
        let fields = try XCTUnwrap(JSONSerialization.jsonObject(with: attributes) as? [String: Any])
        XCTAssertTrue(fields.isEmpty)

        for step in MoltisActivityAttributes.Step.allCases {
            let state = MoltisActivityAttributes.ContentState(
                currentStep: step, previousStep: .tool, secondPreviousStep: .thinking,
                stepStartDate: Date(), stepNumber: 3
            )
            let data = try JSONEncoder().encode(state)
            var wire = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
            XCTAssertEqual(Set(wire.keys), [
                "currentStep", "previousStep", "secondPreviousStep", "stepStartDate", "stepNumber"
            ])
            XCTAssertEqual(try JSONDecoder().decode(MoltisActivityAttributes.ContentState.self, from: data), state)
            XCTAssertEqual(state.isFinished, step == .complete || step == .failed)
            for field in ["currentStep", "previousStep", "secondPreviousStep"] {
                let original = wire.updateValue(UUID().uuidString, forKey: field)
                let untrusted = try JSONSerialization.data(withJSONObject: wire)
                XCTAssertThrowsError(
                    try JSONDecoder().decode(MoltisActivityAttributes.ContentState.self, from: untrusted)
                )
                wire[field] = original
            }
        }
    }

    func testPrivatePostRefusesRedirectsThatPreserveTheBody() async throws {
        let origin = try XCTUnwrap(URL(string: "http://127.0.0.1:9876/confirm"))
        let destination = try XCTUnwrap(URL(string: "https://example.invalid/forward"))
        let policy = RejectRedirect()
        let session = URLSession(configuration: .ephemeral, delegate: policy, delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let task = session.dataTask(with: origin)
        for status in [307, 308] {
            let response = try XCTUnwrap(HTTPURLResponse(
                url: origin, statusCode: status, httpVersion: nil,
                headerFields: ["Location": destination.absoluteString]
            ))
            var proposed = URLRequest(url: destination)
            proposed.httpMethod = "POST"
            proposed.httpBody = Data(UUID().uuidString.utf8)
            let redirected = await policy.urlSession(
                session, task: task, willPerformHTTPRedirection: response, newRequest: proposed
            )
            XCTAssertNil(redirected)
        }
    }
}
