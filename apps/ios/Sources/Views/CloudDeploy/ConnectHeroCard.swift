import SwiftUI

/// Welcome hero and featured DigitalOcean Cloud Deploy card displayed at the
/// top of `ConnectView`.
struct ConnectWelcomeHero: View {
    @EnvironmentObject private var deploy: CloudDeployModel
    let openCloudDeploy: () -> Void

    var body: some View {
        VStack(spacing: MoltisTokens.Space.lg) {
            VStack(spacing: MoltisTokens.Space.sm) {
                GlyphTile(
                    symbol: "sparkles",
                    color: MoltisTokens.Brand.accent,
                    side: 56
                )
                Text("Welcome to Moltis")
                    .font(.title2.bold())
                    .multilineTextAlignment(.center)
                Text(
                    "Your private AI assistant — deploy a personal cloud server in 2 minutes "
                        + "or connect to an existing gateway."
                )
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, MoltisTokens.Space.xs)

            cloudDeployCard
        }
        .listRowBackground(Color.clear)
        .listRowInsets(
            EdgeInsets(
                top: MoltisTokens.Space.sm,
                leading: 0,
                bottom: MoltisTokens.Space.sm,
                trailing: 0
            )
        )
    }

    private var cloudDeployCard: some View {
        Button(action: openCloudDeploy) {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                HStack(alignment: .top, spacing: MoltisTokens.Space.lg) {
                    GlyphTile(
                        symbol: "cloud.bolt.fill",
                        color: MoltisTokens.Brand.digitalOcean,
                        side: MoltisTokens.Size.avatarLarge
                    )
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            Text("Deploy Cloud Assistant")
                                .font(.headline)
                                .foregroundStyle(.primary)
                            if deploy.isDeploying {
                                StatusPill(
                                    text: "\(deploy.elapsedSeconds)s",
                                    color: MoltisTokens.Brand.digitalOcean,
                                    look: .filled,
                                    monospacedDigits: true
                                )
                            } else {
                                StatusPill(
                                    text: "DigitalOcean",
                                    color: MoltisTokens.Brand.digitalOcean,
                                    look: .tinted
                                )
                            }
                        }
                        Text(cardSubtitle)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                    if deploy.isDeploying {
                        WorkingOrbit(color: MoltisTokens.Brand.digitalOcean)
                            .frame(width: MoltisTokens.Icon.md, height: MoltisTokens.Icon.md)
                    } else {
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                }

                if let step = deploy.activeStep {
                    ProgressView(value: step.progress)
                        .tint(MoltisTokens.Brand.digitalOcean)
                } else {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        StatusPill(text: "Auto HTTPS", color: MoltisTokens.Status.idle, look: .neutral)
                        StatusPill(text: "Docker Sandbox", color: .teal, look: .neutral)
                        StatusPill(text: "From $12/mo", color: .secondary, look: .neutral)
                    }
                }
            }
            .padding(MoltisTokens.Space.xl)
            .background(
                MoltisTokens.Brand.digitalOcean.opacity(MoltisTokens.Opacity.bannerFill),
                in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                    .strokeBorder(MoltisTokens.Brand.digitalOcean.opacity(MoltisTokens.Opacity.bannerBorder))
            )
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("connect-deploy-cloud")
    }

    private var cardSubtitle: String {
        if let step = deploy.activeStep {
            return step.title
        }
        if let completed = deploy.completedServerName {
            return "\(completed) is live — tap to finish assistant setup."
        }
        return "Zero desktop required. Automatic HTTPS, Docker sandboxing & instant iOS pairing."
    }
}
