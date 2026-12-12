import XCTest

enum RelayFixture {
    case restricted, packagedOperator

    func accepts(_ mode: String?) -> Bool {
        switch self {
        case .restricted: return mode == "scoped"
        case .packagedOperator: return mode == "local" || mode == "hosted"
        }
    }
}

final class RelayFixtureTests: XCTestCase {
    func testEnrollmentRequiresExplicitFixtureMode() {
        for mode in [nil, "", "unknown"] {
            XCTAssertFalse(RelayFixture.restricted.accepts(mode))
            XCTAssertFalse(RelayFixture.packagedOperator.accepts(mode))
        }
        for mode in ["local", "hosted"] {
            XCTAssertFalse(RelayFixture.restricted.accepts(mode))
            XCTAssertTrue(RelayFixture.packagedOperator.accepts(mode))
        }
        XCTAssertTrue(RelayFixture.restricted.accepts("scoped"))
        XCTAssertFalse(RelayFixture.packagedOperator.accepts("scoped"))
    }
}
