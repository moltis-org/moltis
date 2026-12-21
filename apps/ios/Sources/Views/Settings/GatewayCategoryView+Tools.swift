import SwiftUI

// MARK: - 3. Tools & Integrations

extension GatewayCategoryView {
    @ViewBuilder
    var toolsSections: some View {
        Section {
            Button { onNavigate(.mcpServers) } label: {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                    HStack {
                        Text("\(summary.totalMcpToolCount) tools available")
                            .font(.headline.monospacedDigit())
                            .foregroundStyle(.primary)
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.forward")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                    HStack(spacing: MoltisTokens.Space.lg) {
                        legendItem(
                            color: GatewaySettingsCategory.tools.tint,
                            text: "\(summary.runningMcpCount) MCP online"
                        )
                        legendItem(
                            color: GatewaySettingsCategory.assistant.tint,
                            text: "\(assistantStore.skills.count) skills"
                        )
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xs)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }

        Section("Capabilities") {
            SettingsActionRow(
                title: "Tools",
                detail: "\(summary.totalMcpToolCount)",
                symbol: "wrench.and.screwdriver.fill",
                color: GatewaySettingsCategory.tools.tint,
                subtitle: "Browse what \(assistantName) can use"
            ) { onNavigate(.mcpServers) }

            SettingsActionRow(
                title: "Skills",
                detail: "\(assistantStore.skills.count) installed",
                symbol: "wand.and.stars",
                color: GatewaySettingsCategory.assistant.tint,
                subtitle: "Task instructions"
            ) { onNavigate(.skills) }
        }

        Section("Connections") {
            SettingsActionRow(
                title: "Connectors",
                detail: nil,
                symbol: "link",
                color: MoltisTokens.Status.done,
                subtitle: "Accounts and services"
            ) { onNavigate(.managedSection(.connectors)) }

            SettingsActionRow(
                title: "MCP Servers",
                detail: "\(summary.runningMcpCount) online",
                symbol: "puzzlepiece.extension.fill",
                color: .indigo,
                subtitle: "External tools and resources"
            ) { onNavigate(.mcpServers) }
        }

        Section {
            let pendingCount = connectionStore.approvals.requests.count
            SettingsActionRow(
                title: "Tool Approvals",
                detail: pendingCount > 0 ? "\(pendingCount) pending" : "Ask first",
                symbol: "shield.lefthalf.filled",
                color: GatewaySettingsCategory.security.tint
            ) { onNavigate(.managedSection(.toolApprovals)) }

            SettingsActionRow(
                title: "Sandboxes",
                detail: nil,
                symbol: "shippingbox.fill",
                color: MoltisTokens.Status.unknown
            ) { onNavigate(.managedSection(.sandboxes)) }
        } header: {
            Text("Permissions")
        } footer: {
            Text("Sandbox settings are shared with Security & Access.")
        }
    }

    private func legendItem(color: Color, text: String) -> some View {
        HStack(spacing: MoltisTokens.Space.xs) {
            Circle()
                .fill(color)
                .frame(width: 7, height: 7)
                .accessibilityHidden(true)
            Text(text)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}
