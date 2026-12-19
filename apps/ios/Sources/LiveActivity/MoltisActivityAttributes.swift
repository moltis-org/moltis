import ActivityKit
import Foundation

/// Only fixed progress labels can reach the Lock Screen or Dynamic Island.
/// Never add user prompts, tool arguments, hostnames, or secrets here.
struct MoltisActivityAttributes: ActivityAttributes {
    enum Step: String, Codable, CaseIterable {
        case starting = "Starting..."
        case thinking = "Thinking..."
        case reasoning = "Reasoning..."
        case tool = "Using a tool..."
        case approvalNeeded = "Approval needed"
        case deploying = "Deploying cloud VM..."
        case retrying = "Retrying..."
        case writing = "Writing response..."
        case complete = "Complete"
        case failed = "Error"

        var icon: String {
            switch self {
            case .starting: "sparkles"
            case .thinking: "brain.head.profile"
            case .reasoning: "brain"
            case .tool: "wrench.and.screwdriver"
            case .approvalNeeded: "hand.raised.fill"
            case .deploying: "cloud.bolt.fill"
            case .retrying: "arrow.clockwise"
            case .writing: "text.cursor"
            case .complete: "checkmark.circle.fill"
            case .failed: "exclamationmark.triangle.fill"
            }
        }

        var compactLabel: String {
            switch self {
            case .starting: "Starting"
            case .thinking: "Thinking"
            case .reasoning: "Reasoning"
            case .tool: "Tool"
            case .approvalNeeded: "Approve"
            case .deploying: "Deploy"
            case .retrying: "Retrying"
            case .writing: "Writing"
            case .complete: "Done"
            case .failed: "Error"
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
