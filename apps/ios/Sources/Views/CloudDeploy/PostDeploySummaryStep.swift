import SwiftUI

/// Step 6: Ready to Go — summary checklist of all configured steps (each tappable
/// to jump back and tweak) plus the Morning Brief starter routine toggle.
struct PostDeploySummaryStep: View {
    @ObservedObject var model: PostDeployOnboardingModel

    var body: some View {
        List {
            heroSection
            checklistSection
            routineSection
        }
        .listStyle(.insetGrouped)
    }

    private var heroSection: some View {
        Section {
            VStack(spacing: MoltisTokens.Space.md) {
                Text(model.assistantEmoji)
                    .font(.system(size: 52))
                    .frame(width: 80, height: 80)
                    .background(
                        MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint),
                        in: Circle()
                    )

                VStack(spacing: MoltisTokens.Space.xs) {
                    Text("\(displayAssistantName) is Ready")
                        .font(.title2.bold())
                    Text(model.server.baseURL.absoluteString)
                        .font(.footnote.monospaced())
                        .foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, MoltisTokens.Space.lg)
            .listRowBackground(Color.clear)
        }
    }

    private var checklistSection: some View {
        Section("Setup Summary") {
            summaryRow(
                step: .security,
                symbol: "checkmark.shield.fill",
                color: MoltisTokens.Status.done,
                title: "Security",
                detail: model.securitySummary
            )

            summaryRow(
                step: .identity,
                symbol: "person.crop.circle.fill",
                color: MoltisTokens.Brand.digitalOcean,
                title: "Identity & Timezone",
                detail: model.identitySummary
            )

            summaryRow(
                step: .models,
                symbol: "sparkles",
                color: MoltisTokens.Brand.accent,
                title: "Language Models",
                detail: modelsSummaryText
            )

            summaryRow(
                step: .voice,
                symbol: "waveform",
                color: .purple,
                title: "Voice",
                detail: model.voiceSummary
            )

            summaryRow(
                step: .channels,
                symbol: "bubble.left.and.bubble.right.fill",
                color: .teal,
                title: "Channels",
                detail: model.channelsSummary
            )
        }
    }

    private var routineSection: some View {
        Section {
            Toggle(isOn: $model.enableMorningBrief) {
                CloudDeployRow(
                    title: "Morning Brief Routine",
                    detail: "Daily 8:00 AM summary in \(model.userTimezone)",
                    symbol: "sun.horizon.fill",
                    color: .orange
                )
            }
        } header: {
            Text("Starter Routine")
        } footer: {
            Text("Creates a scheduled cron job you can edit or pause anytime in Routines.")
        }
    }

    private var displayAssistantName: String {
        let trimmed = model.assistantName.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "Moltis" : trimmed
    }

    private var modelsSummaryText: String {
        let names = model.configuredModelDisplayNames
        if !names.isEmpty {
            return names.joined(separator: ", ")
        }
        let acp = model.installedACPAgents.map(\.name)
        if !acp.isEmpty {
            return "ACP: \(acp.joined(separator: ", "))"
        }
        return "None yet — add anytime in Settings"
    }

    private func summaryRow(
        step: PostDeployOnboardingStep,
        symbol: String,
        color: Color,
        title: String,
        detail: String
    ) -> some View {
        Button {
            model.jumpTo(step)
        } label: {
            HStack(spacing: MoltisTokens.Space.md) {
                SettingsIcon(symbol: symbol, color: color)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(title)
                        .font(.body.weight(.medium))
                        .foregroundStyle(.primary)
                    Text(detail)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
