import SwiftUI

struct MoltisExitDemo {
    let perform: () -> Void
    func callAsFunction() { perform() }
}

private struct MoltisExitDemoKey: EnvironmentKey {
    static let defaultValue: MoltisExitDemo? = nil
}

extension EnvironmentValues {
    var moltisExitDemo: MoltisExitDemo? {
        get { self[MoltisExitDemoKey.self] }
        set { self[MoltisExitDemoKey.self] = newValue }
    }
}

/// Compact floating capsule shown while exploring Moltis in offline Demo Mode,
/// modeled after Sheprd's `DemoBar`.
struct DemoModeBar: View {
    let onEnd: () -> Void
    let onConnect: () -> Void

    var body: some View {
        HStack(spacing: MoltisTokens.Space.lg) {
            VStack(alignment: .leading, spacing: 1) {
                Text("Demo Mode")
                    .font(.subheadline.weight(.semibold))
                Text("Sample data · Nothing is sent")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            Spacer(minLength: MoltisTokens.Space.sm)

            Button("End", action: onEnd)
                .moltisButtonKind(.secondary)
                .controlSize(.small)
                .accessibilityIdentifier("demo-bar-end")

            Button("Connect", action: onConnect)
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.accentSolid)
                .controlSize(.small)
                .accessibilityIdentifier("demo-bar-connect")
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.vertical, 10)
        .moltisGlassCard(cornerRadius: 20)
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.top, MoltisTokens.Space.xs)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("demo-mode-bar")
    }
}
