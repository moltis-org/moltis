import Foundation

/// Ordered steps in the 6-step native iOS post-deploy onboarding wizard.
enum PostDeployOnboardingStep: Int, CaseIterable, Identifiable, Sendable {
    case security = 1
    case identity = 2
    case models = 3
    case voice = 4
    case channels = 5
    case summary = 6

    var id: Int { rawValue }

    static var totalCount: Int { allCases.count }

    var title: String {
        switch self {
        case .security: "Security & Passkey"
        case .identity: "Identity & Timezone"
        case .models: "Language Models"
        case .voice: "Voice (Optional)"
        case .channels: "Channels (Optional)"
        case .summary: "Ready to Go"
        }
    }

    var shortTitle: String {
        switch self {
        case .security: "Security"
        case .identity: "Identity"
        case .models: "Models"
        case .voice: "Voice"
        case .channels: "Channels"
        case .summary: "Ready"
        }
    }

    var nextStep: Self? {
        Self(rawValue: rawValue + 1)
    }

    var previousStep: Self? {
        Self(rawValue: rawValue - 1)
    }

    var nextLabel: String {
        if let next = nextStep {
            return "Next: \(next.shortTitle)"
        }
        return "Final step"
    }

    var progressFraction: Double {
        Double(rawValue) / Double(Self.totalCount)
    }

    var isSkippable: Bool {
        switch self {
        case .voice, .channels: true
        case .security, .identity, .models, .summary: false
        }
    }

    var primaryButtonTitle: String {
        switch self {
        case .security: "Continue"
        case .identity: "Save & Continue"
        case .models: "Continue"
        case .voice: "Continue"
        case .channels: "Continue"
        case .summary: "Start Chatting"
        }
    }
}
