import SwiftUI

/// One subscription (ChatGPT, Claude, Antigravity, Copilot…) backed by a coding
/// agent on the gateway. Tapping opens sign-in, installing the agent first if needed.
struct MembershipAgentRow: View {
    let agent: ManagedAgent
    let isStarting: Bool
    let enabled: Bool
    let action: () -> Void

    private var unavailable: Bool { !agent.installed && !agent.installable }
    private var installing: Bool { agent.isInstalling || isStarting }

    var body: some View {
        Button(action: action) {
            HStack(spacing: MoltisTokens.Space.lg) {
                OnboardingBrandIcon(spec: agent.brandIcon, size: MoltisTokens.Size.settingsTile)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(agent.membershipTitle).foregroundStyle(.primary)
                    if let membership = agent.membership {
                        Text(membership).font(.footnote).foregroundStyle(.secondary)
                    }
                    if unavailable, let hint = agent.loginHint, !hint.isEmpty {
                        Text((try? AttributedString(markdown: hint)) ?? AttributedString(hint))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                }
                Spacer(minLength: MoltisTokens.Space.md)
                trailing
            }
            .contentShape(Rectangle())
        }
        .tint(.primary)
        .disabled(!enabled)
        .accessibilityElement(children: .combine)
        .accessibilityValue(MembershipAgentState(agent, installing: installing).label)
    }

    @ViewBuilder
    private var trailing: some View {
        switch MembershipAgentState(agent, installing: installing) {
        case .signedIn:
            ProviderStatePill(configured: true, label: "Signed in")
        case .signingIn:
            StatusPill(
                text: "Signing in", color: MoltisTokens.Status.working,
                ink: MoltisTokens.StatusInk.working, look: .tinted
            )
        case .installing:
            ProgressView().controlSize(.small)
        case .unavailable:
            ProviderStatePill(configured: false, label: "Not on gateway")
        case .signIn, .install:
            Text(MembershipAgentState(agent, installing: installing).label)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(MoltisTokens.Brand.accentInk)
        }
    }
}

/// What a membership row offers next.
enum MembershipAgentState: Equatable {
    case signedIn
    case signingIn
    case signIn
    case installing
    case install
    case unavailable

    init(_ agent: ManagedAgent, installing: Bool = false) {
        if installing || agent.isInstalling {
            self = .installing
        } else if !agent.installed {
            self = agent.installable ? .install : .unavailable
        } else if agent.auth?.isInProgress == true {
            self = .signingIn
        } else {
            self = agent.authenticated ? .signedIn : .signIn
        }
    }

    var label: String {
        switch self {
        case .signedIn: "Signed in"
        case .signingIn: "Signing in"
        case .signIn: "Sign In"
        case .installing: "Installing"
        case .install: "Install"
        case .unavailable: "Not installed on gateway"
        }
    }
}
