import SwiftUI

/// Variant D compact progress header: 40pt circular progress ring (`X/6`),
/// bold current step title, `"Next: …"` subtitle, and quick step menu.
struct OnboardingProgressHeader: View {
    let currentStep: PostDeployOnboardingStep
    let onSelectStep: (PostDeployOnboardingStep) -> Void
    let onSkip: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: MoltisTokens.Space.lg) {
            progressRing

            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                Text(currentStep.title)
                    .font(.headline)
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                Text(currentStep.nextLabel)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            trailingControl
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.vertical, MoltisTokens.Space.md)
        .background(.regularMaterial)
        .overlay(alignment: .bottom) { Divider() }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("onboarding-progress-header")
    }

    private var progressRing: some View {
        ZStack {
            Circle()
                .stroke(
                    MoltisTokens.Brand.accent.opacity(0.18),
                    lineWidth: 3.5
                )

            Circle()
                .trim(from: 0, to: currentStep.progressFraction)
                .stroke(
                    MoltisTokens.Brand.accent,
                    style: StrokeStyle(lineWidth: 3.5, lineCap: .round)
                )
                .rotationEffect(.degrees(-90))
                .animation(reduceMotion ? nil : .snappy(duration: 0.28), value: currentStep)

            Text("\(currentStep.rawValue)/\(PostDeployOnboardingStep.totalCount)")
                .font(.caption.weight(.bold).monospacedDigit())
                .foregroundStyle(.primary)
        }
        .frame(width: 40, height: 40)
        .accessibilityLabel("Step \(currentStep.rawValue) of \(PostDeployOnboardingStep.totalCount)")
    }

    @ViewBuilder
    private var trailingControl: some View {
        HStack(spacing: MoltisTokens.Space.sm) {
            if let onSkip, currentStep.isSkippable {
                Button("Skip", action: onSkip)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("onboarding-header-skip")
            }

            Menu {
                ForEach(PostDeployOnboardingStep.allCases) { item in
                    Button {
                        onSelectStep(item)
                    } label: {
                        Label(
                            "\(item.rawValue). \(item.title)",
                            systemImage: item == currentStep
                                ? "checkmark.circle.fill"
                                : (item.rawValue < currentStep.rawValue ? "checkmark.circle" : "circle")
                        )
                    }
                }
            } label: {
                Image(systemName: "list.bullet")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 32, height: 32)
                    .background(Color(.secondarySystemFill), in: Circle())
            }
            .tint(.secondary)
            .accessibilityLabel("All onboarding steps")
        }
    }
}
