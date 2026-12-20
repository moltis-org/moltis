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
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            bottomBar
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

    private var bottomBar: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            if model.step.previousStep != nil {
                Button {
                    withAnimation(reduceMotion ? nil : .snappy) {
                        model.goBack()
                    }
                } label: {
                    Label("Back", systemImage: "chevron.left")
                        .labelStyle(.titleOnly)
                }
                .moltisButtonKind(.secondary)
                .controlSize(.large)
                .disabled(model.isBusy)
                .accessibilityIdentifier("onboarding-back")
            }

            Button {
                handlePrimaryAction()
            } label: {
                HStack(spacing: MoltisTokens.Space.sm) {
                    if model.isBusy { ProgressView() }
                    Text(model.isBusy ? "Working…" : model.step.primaryButtonTitle)
                        .frame(maxWidth: .infinity)
                }
            }
            .moltisButtonKind(.prominent)
            .tint(MoltisTokens.Brand.accent)
            .controlSize(.large)
            .disabled(model.isBusy)
            .accessibilityIdentifier("onboarding-primary-cta")
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.vertical, MoltisTokens.Space.lg)
        .background(.regularMaterial)
        .overlay(alignment: .top) { Divider() }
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
