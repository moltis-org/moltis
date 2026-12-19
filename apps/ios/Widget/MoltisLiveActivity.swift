import ActivityKit
import SwiftUI
import WidgetKit

struct MoltisLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: MoltisActivityAttributes.self) { context in
            lockScreenView(context: context)
                .activityBackgroundTint(.black.opacity(0.86))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    statusGlyph(for: context.state)
                        .padding(.leading, 4)
                }

                DynamicIslandExpandedRegion(.center) {
                    VStack(spacing: 2) {
                        Text(context.state.headerTitle)
                            .font(.headline)
                            .lineLimit(1)
                        let subtitleColor: Color = context.state.currentStep == .approvalNeeded
                            ? context.state.tint : .secondary
                        Text(context.state.currentStep.rawValue)
                            .font(.subheadline)
                            .foregroundStyle(subtitleColor)
                            .lineLimit(1)
                    }
                }

                DynamicIslandExpandedRegion(.trailing) {
                    if context.state.isFinished {
                        Text(context.state.currentStep.compactLabel)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(context.state.tint)
                            .padding(.trailing, 4)
                    } else {
                        Text(context.state.stepStartDate, style: .timer)
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: 48, alignment: .trailing)
                            .padding(.trailing, 4)
                    }
                }

                DynamicIslandExpandedRegion(.bottom) {
                    expandedBottom(context: context)
                }
            } compactLeading: {
                Image(systemName: context.state.currentStep.icon)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(context.state.tint)
            } compactTrailing: {
                Text(context.state.currentStep.compactLabel)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(context.state.usesTintedCompactText ? context.state.tint : .primary)
                    .lineLimit(1)
            } minimal: {
                Image(systemName: context.state.currentStep.icon)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(context.state.tint)
            }
        }
    }

    @ViewBuilder
    private func statusGlyph(for state: MoltisActivityAttributes.ContentState) -> some View {
        ZStack {
            Circle()
                .fill(state.tint.opacity(0.22))
                .frame(width: 28, height: 28)
            Image(systemName: state.currentStep.icon)
                .font(.caption.weight(.semibold))
                .foregroundStyle(state.tint)
        }
    }

    @ViewBuilder
    private func expandedBottom(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        if context.state.currentStep == .approvalNeeded {
            HStack(spacing: 6) {
                Image(systemName: "exclamationmark.circle.fill")
                    .font(.caption2)
                    .foregroundStyle(context.state.tint)
                Text("Open Moltis to review and approve")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(.primary)
                Spacer()
            }
            .padding(.horizontal, 4)
        } else if let previousStep = context.state.previousStep {
            HStack(spacing: 6) {
                Image(systemName: "checkmark.circle.fill")
                    .font(.caption2)
                    .foregroundStyle(LiveActivityPalette.complete)
                Text(previousStep.rawValue)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                Spacer()
                if context.state.stepNumber > 0 {
                    Text("Step \(context.state.stepNumber)")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.tertiary)
                }
            }
            .padding(.horizontal, 4)
        }
    }

    // MARK: - Lock Screen layout

    @ViewBuilder
    private func lockScreenView(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        VStack(spacing: 12) {
            HStack {
                Label(context.state.headerTitle, systemImage: context.state.currentStep.icon)
                    .font(.subheadline.bold())
                    .foregroundStyle(.white)
                Spacer()
                Text(context.state.currentStep.compactLabel)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(context.state.tint)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(context.state.tint.opacity(0.22), in: Capsule())
            }

            centerContent(context: context)
                .frame(height: 64)

            footerRow(context: context)
        }
        .padding(16)
    }

    @ViewBuilder
    private func centerContent(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        if context.state.isFinished || context.state.currentStep == .approvalNeeded {
            HStack(spacing: 10) {
                Image(systemName: context.state.currentStep.icon)
                    .font(.title2)
                    .foregroundStyle(context.state.tint)
                VStack(alignment: .leading, spacing: 2) {
                    Text(context.state.currentStep.rawValue)
                        .font(.body.bold())
                        .foregroundStyle(.white)
                    if context.state.currentStep == .approvalNeeded {
                        Text("Tap to review in Moltis")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer()
            }
        } else if let previousStep = context.state.previousStep {
            ZStack {
                if let secondPrev = context.state.secondPreviousStep {
                    IntentCardView(stepText: secondPrev.rawValue, isTopCard: false)
                }
                IntentCardView(stepText: previousStep.rawValue, isTopCard: true)
            }
        } else {
            HStack(spacing: 10) {
                ProgressView()
                    .tint(context.state.tint)
                Text(context.state.currentStep.rawValue)
                    .font(.subheadline)
                    .foregroundStyle(.white.opacity(0.9))
                Spacer()
            }
        }
    }

    @ViewBuilder
    private func footerRow(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        HStack(spacing: 8) {
            Circle()
                .fill(context.state.tint)
                .frame(width: 8, height: 8)

            Text(context.state.currentStep.rawValue)
                .font(.caption)
                .foregroundStyle(.white)
                .lineLimit(1)

            Spacer()

            if !context.state.isFinished {
                Text(context.state.stepStartDate, style: .timer)
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
    }
}

private enum LiveActivityPalette {
    static let approval = Color(red: 0.90, green: 0.28, blue: 0.30)
    static let deploying = Color(red: 0.0, green: 0.50, blue: 1.0)
    static let complete = Color(red: 0.07, green: 0.65, blue: 0.58)
    static let working = Color(red: 0.96, green: 0.65, blue: 0.14)
    static let accent = Color(red: 0.88, green: 0.42, blue: 0.26)
}

private extension MoltisActivityAttributes.ContentState {
    var headerTitle: String {
        currentStep == .deploying ? "Moltis Cloud" : "Moltis"
    }

    var usesTintedCompactText: Bool {
        switch currentStep {
        case .approvalNeeded, .deploying, .complete, .failed: true
        default: false
        }
    }

    var tint: Color {
        switch currentStep {
        case .approvalNeeded, .failed: LiveActivityPalette.approval
        case .deploying: LiveActivityPalette.deploying
        case .complete: LiveActivityPalette.complete
        case .starting: LiveActivityPalette.accent
        case .thinking, .reasoning, .tool, .retrying, .writing: LiveActivityPalette.working
        }
    }
}
