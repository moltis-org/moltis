import ActivityKit
import Foundation

/// Only fixed progress labels can reach the Lock Screen or Dynamic Island.
struct MoltisActivityAttributes: ActivityAttributes {
    enum Step: String, Codable, CaseIterable {
        case starting = "Starting..."
        case thinking = "Thinking..."
        case reasoning = "Reasoning..."
        case tool = "Using a tool..."
        case retrying = "Retrying..."
        case writing = "Writing response..."
        case complete = "Complete"
        case failed = "Error"

        var icon: String {
            switch self {
            case .starting: return "sparkles"
            case .thinking: return "brain.head.profile"
            case .reasoning: return "brain"
            case .tool: return "gearshape"
            case .retrying: return "arrow.clockwise"
            case .writing: return "text.cursor"
            case .complete: return "checkmark.circle"
            case .failed: return "exclamationmark.triangle"
            }
        }
    }

    struct ContentState: Codable, Hashable {
        let currentStep: Step
        var previousStep: Step?
        var secondPreviousStep: Step?
        let stepStartDate: Date
        let stepNumber: Int

        var isFinished: Bool { currentStep == .complete || currentStep == .failed }
    }
}
