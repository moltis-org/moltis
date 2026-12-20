import SwiftUI

/// Step 5: Channels (Optional) — all 8 Moltis channels with authentic brand icons,
/// inline step-by-step bot-token setup guides matching Web onboarding, and direct forms.
struct PostDeployChannelsStep: View {
    @ObservedObject var model: PostDeployOnboardingModel
    @State private var expandedChannel: OnboardingChannelType?

    var body: some View {
        List {
            if !model.connectedChannels.isEmpty {
                connectedSection
            }

            Section {
                ForEach(OnboardingChannelType.allCases) { channel in
                    channelRow(channel)
                }
            } header: {
                Text("Messaging Channels")
            } footer: {
                Text("Channel settings are saved in your server database (`moltis.db`). "
                     + "You can skip this step and connect channels anytime from Settings.")
            }
        }
        .listStyle(.insetGrouped)
    }

    private var connectedSection: some View {
        Section {
            ForEach(model.connectedChannels) { item in
                HStack(spacing: MoltisTokens.Space.md) {
                    OnboardingBrandIcon(spec: item.type.icon, size: 28)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        Text(item.type.displayName)
                            .font(.subheadline.weight(.semibold))
                        Text(item.accountID)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    StatusPill(text: "Connected", color: MoltisTokens.Status.done, look: .tinted)
                }
            }
        } header: {
            Text("Connected")
        }
    }

    private func channelRow(_ channel: OnboardingChannelType) -> some View {
        let isConnected = model.connectedChannels.contains { $0.type == channel }
        let isExpanded = expandedChannel == channel

        return VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Button {
                withAnimation(.snappy) {
                    expandedChannel = isExpanded ? nil : channel
                }
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    OnboardingBrandIcon(spec: channel.icon)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            Text(channel.displayName)
                                .font(.body.weight(.medium))
                                .foregroundStyle(.primary)
                            if isConnected {
                                StatusPill(text: "Connected", color: MoltisTokens.Status.done, look: .tinted)
                            }
                        }
                        Text(channel.subtitle)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                Divider()
                OnboardingChannelInlineForm(
                    model: model,
                    channel: channel,
                    onConnected: { expandedChannel = nil }
                )
            }
        }
        .padding(.vertical, MoltisTokens.Space.xxs)
    }
}
