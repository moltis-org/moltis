import ActivityKit
import Foundation
import os

@MainActor
final class LiveActivityManager {
    private let logger = Logger(subsystem: "org.moltis.ios", category: "live-activity")
    private var currentActivity: Activity<MoltisActivityAttributes>?
    private var lastUpdateDate = Date.distantPast
    private var pendingUpdate: MoltisActivityAttributes.ContentState?
    private var debounceTask: Task<Void, Never>?

    /// Minimum interval between Live Activity updates (Apple recommends >= 1s).
    private let debounceInterval: TimeInterval = 1.0

    private var stepHistory: [MoltisActivityAttributes.Step] = []
    private var currentStepNumber = 0

    // MARK: - Start

    func startActivity(initialStep: MoltisActivityAttributes.Step = .starting) {
        dismiss()
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            logger.debug("Live Activities not enabled")
            return
        }

        let initialState = MoltisActivityAttributes.ContentState(
            currentStep: initialStep, stepStartDate: Date(), stepNumber: 0
        )

        do {
            let activity = try Activity.request(
                attributes: MoltisActivityAttributes(),
                content: ActivityContent(state: initialState, staleDate: nil),
                pushType: nil
            )
            currentActivity = activity
            stepHistory = []
            currentStepNumber = 0
            logger.info("Started Live Activity: \(activity.id)")
        } catch {
            logger.error("Failed to start Live Activity: \(error.localizedDescription)")
        }
    }

    // MARK: - Update step

    func updateStep(_ step: MoltisActivityAttributes.Step, stepNumber: Int) {
        guard currentActivity != nil else { return }

        currentStepNumber = stepNumber

        // Build step history for stacked cards
        let previousStep = stepHistory.last
        let secondPreviousStep = stepHistory.count >= 2
            ? stepHistory[stepHistory.count - 2] : nil

        if step != stepHistory.last {
            if stepHistory.count == 2 { stepHistory.removeFirst() }
            stepHistory.append(step)
        }

        let state = MoltisActivityAttributes.ContentState(
            currentStep: step,
            previousStep: previousStep,
            secondPreviousStep: secondPreviousStep,
            stepStartDate: Date(),
            stepNumber: stepNumber
        )

        debouncedUpdate(state)
    }

    // MARK: - End

    func endActivity(success: Bool) {
        guard let activity = currentActivity else { return }

        debounceTask?.cancel()
        debounceTask = nil

        pendingUpdate = nil
        let finalState = MoltisActivityAttributes.ContentState(
            currentStep: success ? .complete : .failed,
            previousStep: stepHistory.last,
            secondPreviousStep: stepHistory.count >= 2
                ? stepHistory[stepHistory.count - 2] : nil,
            stepStartDate: Date(),
            stepNumber: currentStepNumber + 1
        )

        Task {
            await activity.end(
                .init(state: finalState, staleDate: nil),
                dismissalPolicy: .after(.now + 8)
            )
            logger.info("Ended Live Activity (success: \(success))")
        }

        currentActivity = nil
        stepHistory = []
        currentStepNumber = 0
    }

    // MARK: - Private

    private func debouncedUpdate(_ state: MoltisActivityAttributes.ContentState) {
        pendingUpdate = state

        let now = Date()
        let elapsed = now.timeIntervalSince(lastUpdateDate)

        if elapsed >= debounceInterval {
            performUpdate(state)
        } else {
            debounceTask?.cancel()
            debounceTask = Task {
                let remaining = debounceInterval - elapsed
                try? await Task.sleep(for: .seconds(remaining))
                guard !Task.isCancelled, let pending = pendingUpdate else { return }
                performUpdate(pending)
            }
        }
    }

    private func performUpdate(_ state: MoltisActivityAttributes.ContentState) {
        guard let activity = currentActivity else { return }
        lastUpdateDate = Date()
        pendingUpdate = nil

        Task {
            await activity.update(.init(state: state, staleDate: nil))
        }
    }

    func dismiss() {
        debounceTask?.cancel()
        debounceTask = nil
        pendingUpdate = nil
        guard let activity = currentActivity else { return }
        Task {
            await activity.end(nil, dismissalPolicy: .immediate)
        }
        currentActivity = nil
    }
}
