import ActivityKit
import SwiftUI
import WidgetKit

struct MoltisLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: MoltisActivityAttributes.self) { context in
            // MARK: - Lock Screen Banner
            lockScreenView(context: context)
                .activityBackgroundTint(.black.opacity(0.85))
        } dynamicIsland: { context in
            DynamicIsland {
                // MARK: - Expanded regions
                DynamicIslandExpandedRegion(.leading) {
                    Circle()
                        .fill(context.state.tint)
                        .frame(width: 12, height: 12)
                        .padding(.leading, 4)
                }

                DynamicIslandExpandedRegion(.center) {
                    VStack(spacing: 2) {
                        Text("Moltis")
                            .font(.headline)
                            .lineLimit(1)
                        Text(context.state.currentStep.rawValue)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }

                DynamicIslandExpandedRegion(.trailing) {
                    Text("Step \(context.state.stepNumber)")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }

                DynamicIslandExpandedRegion(.bottom) {
                    if let previousStep = context.state.previousStep {
                        HStack(spacing: 6) {
                            Image(systemName: "checkmark.circle.fill")
                                .font(.caption2)
                                .foregroundStyle(.green)
                            Text(previousStep.rawValue)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                            Spacer()
                        }
                        .padding(.horizontal, 4)
                    }
                }
            } compactLeading: {
                Circle()
                    .fill(context.state.tint)
                    .frame(width: 10, height: 10)
            } compactTrailing: {
                if context.state.isFinished {
                    Text(context.state.currentStep == .complete ? "Done" : "Error")
                        .font(.caption2)
                        .foregroundStyle(context.state.tint)
                } else {
                    Text(context.state.currentStep.rawValue)
                        .font(.caption2)
                        .lineLimit(1)
                        .frame(maxWidth: 60)
                }
            } minimal: {
                Circle()
                    .fill(context.state.tint)
                    .frame(width: 8, height: 8)
            }
        }
    }

    // MARK: - Lock Screen layout

    @ViewBuilder
    private func lockScreenView(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        VStack(spacing: 12) {
            Label("Moltis", systemImage: "sparkles")
                .font(.subheadline.bold())
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity, alignment: .leading)

            // Center: step cards or waiting state
            centerContent(context: context)
                .frame(height: 70)

            // Footer: current step with timer
            footerRow(context: context)
        }
        .padding(16)
    }

    @ViewBuilder
    private func centerContent(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        if context.state.isFinished {
            // Finished state
            HStack(spacing: 8) {
                Image(systemName: context.state.currentStep.icon)
                    .font(.title2)
                    .foregroundStyle(context.state.tint)
                Text(context.state.currentStep.rawValue)
                    .font(.body.bold())
                    .foregroundStyle(.white)
            }
        } else if let previousStep = context.state.previousStep {
            // Stacked completed step cards
            ZStack {
                if let secondPrev = context.state.secondPreviousStep {
                    IntentCardView(stepText: secondPrev.rawValue, isTopCard: false)
                }
                IntentCardView(stepText: previousStep.rawValue, isTopCard: true)
            }
        } else {
            ProgressView()
                .tint(.white)
        }
    }

    @ViewBuilder
    private func footerRow(
        context: ActivityViewContext<MoltisActivityAttributes>
    ) -> some View {
        HStack(spacing: 8) {
            Image(systemName: context.state.currentStep.icon)
                .font(.caption)
                .foregroundStyle(context.state.tint)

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

private extension MoltisActivityAttributes.ContentState {
    var tint: Color {
        switch currentStep {
        case .complete: return .green
        case .failed: return .red
        default: return .blue
        }
    }
}
