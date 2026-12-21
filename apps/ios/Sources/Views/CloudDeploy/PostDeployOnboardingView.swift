import SwiftUI

/// 6-step native iOS post-deploy onboarding wizard using the Variant D compact
/// circular progress header (`1/6`..`6/6` ring + step title + `"Next: …"`).
struct PostDeployOnboardingView: View {
    let server: ServerConnection
    let onComplete: () -> Void

    @EnvironmentObject private var authManager: AuthManager
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @StateObject private var model: PostDeployOnboardingModel

    init(
        server: ServerConnection,
        initialBootstrapPassword: String? = nil,
        initialStep: PostDeployOnboardingStep = .security,
        onComplete: @escaping () -> Void
    ) {
        self.server = server
        self.onComplete = onComplete
        _model = StateObject(
            wrappedValue: PostDeployOnboardingModel(
                server: server,
                bootstrapPassword: initialBootstrapPassword,
                initialStep: initialStep
            )
        )
    }

    var body: some View {
        VStack(spacing: 0) {
            OnboardingProgressHeader(
                currentStep: model.step,
                onSelectStep: { target in
                    withAnimation(reduceMotion ? nil : .snappy) {
                        model.jumpTo(target)
                    }
                },
                onSkip: model.step.isSkippable ? { advanceStep() } : nil
            )
            .disabled(model.isBusy)

            if let errorMessage = model.errorMessage {
                BannerCard(
                    symbol: "exclamationmark.triangle.fill",
                    tint: MoltisTokens.Status.blocked,
                    title: "Could Not Save Step",
                    message: errorMessage,
                    dismiss: { model.errorMessage = nil }
                )
                .padding(.horizontal, MoltisTokens.Space.xl)
                .padding(.top, MoltisTokens.Space.md)
            }

            stepContent
                .disabled(model.isBusy && model.step == .identity)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            OnboardingActionBar(
                step: model.step,
                isBusy: model.isBusy,
                onBack: {
                    withAnimation(reduceMotion ? nil : .snappy) {
                        model.goBack()
                    }
                },
                onPrimary: handlePrimaryAction
            )
        }
        .navigationTitle("Set Up \(server.name)")
        .navigationBarTitleDisplayMode(.inline)
        .task { await model.start() }
        .onDisappear { model.cleanup() }
    }

    @ViewBuilder
    private var stepContent: some View {
        switch model.step {
        case .security:
            PostDeploySecurityStep(model: model)
        case .identity:
            PostDeployIdentityStep(model: model)
        case .models:
            PostDeployModelsStep(model: model)
        case .voice:
            PostDeployVoiceStep(model: model)
        case .channels:
            PostDeployChannelsStep(model: model)
        case .summary:
            PostDeploySummaryStep(model: model)
        }
    }

    private func advanceStep() {
        withAnimation(reduceMotion ? nil : .snappy) {
            model.goNext()
        }
    }

    private func handlePrimaryAction() {
        switch model.step {
        case .identity:
            Task { await model.saveIdentityAndContinue(authManager: authManager) }
        case .summary:
            Task {
                let done = await model.finishOnboarding(authManager: authManager)
                if done { onComplete() }
            }
        case .security, .models, .voice, .channels:
            advanceStep()
        }
    }
}

struct OnboardingActionBar: View {
    let step: PostDeployOnboardingStep
    let isBusy: Bool
    let onBack: () -> Void
    let onPrimary: () -> Void

    var body: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            if step.previousStep != nil {
                Button(action: onBack) {
                    Text("Back").frame(minHeight: 30)
                }
                .moltisButtonKind(.secondary)
                .accessibilityIdentifier("onboarding-back")
            }

            Spacer(minLength: 0)

            Button(action: onPrimary) {
                Text(step.primaryButtonTitle)
                    .frame(minHeight: 30)
                    .opacity(isBusy ? 0 : 1)
                    .overlay {
                        if isBusy {
                            ProgressView().controlSize(.small)
                        }
                    }
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accent)
            .accessibilityLabel(isBusy ? "Working…" : step.primaryButtonTitle)
            .accessibilityIdentifier("onboarding-primary-cta")
        }
        .controlSize(.regular)
        .disabled(isBusy)
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.vertical, MoltisTokens.Space.xs)
        .background(.regularMaterial)
        .overlay(alignment: .top) { Divider() }
    }
}
