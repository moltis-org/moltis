import SwiftUI

/// Step 3: Language Models — Memberships (GitHub Copilot, Copilot Enterprise,
/// OpenAI Codex, Kimi Code), Popular API Keys, expandable "More Providers" covering
/// all supported Moltis cloud providers + Custom URL, and ACP Coding Agents.
struct PostDeployModelsStep: View {
    @ObservedObject var model: PostDeployOnboardingModel

    @State private var expandedProviderID: String?
    @State private var showMoreProviders = false
    @State private var moreSearchText = ""

    private var filteredMoreProviders: [OnboardingLLMProvider] {
        let query = moreSearchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return PostDeployOnboardingCatalog.moreAPIKeyProviders }
        return PostDeployOnboardingCatalog.moreAPIKeyProviders.filter {
            $0.displayName.localizedCaseInsensitiveContains(query)
                || $0.subtitle.localizedCaseInsensitiveContains(query)
        }
    }

    var body: some View {
        List {
            if !model.configuredModelDisplayNames.isEmpty {
                configuredSummarySection
            }
            membershipsSection
            popularAPIKeysSection
            moreProvidersSection
            acpAgentsSection
        }
        .listStyle(.insetGrouped)
    }

    private var configuredSummarySection: some View {
        Section {
            HStack(spacing: MoltisTokens.Space.md) {
                Image(systemName: "checkmark.circle.fill")
                    .foregroundStyle(MoltisTokens.Status.done)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text("Configured Providers")
                        .font(.subheadline.weight(.semibold))
                    Text(model.configuredModelDisplayNames.joined(separator: ", "))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private var membershipsSection: some View {
        Section {
            ForEach(PostDeployOnboardingCatalog.membershipProviders) { provider in
                providerRow(provider)
            }
        } header: {
            Text("Memberships & OAuth")
        } footer: {
            Text("Use an existing GitHub Copilot, Copilot Enterprise, ChatGPT, or Kimi Code "
                 + "membership without separate API billing.")
        }
    }

    private var popularAPIKeysSection: some View {
        Section {
            ForEach(PostDeployOnboardingCatalog.popularAPIKeyProviders) { provider in
                providerRow(provider)
            }
        } header: {
            Text("Popular API Keys")
        }
    }

    private var moreProvidersSection: some View {
        Section {
            Button {
                withAnimation(.snappy) { showMoreProviders.toggle() }
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    SettingsIcon(symbol: "ellipsis.circle.fill", color: MoltisTokens.Brand.accent)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        Text("More Providers")
                            .font(.body.weight(.medium))
                            .foregroundStyle(.primary)
                        Text("Groq, xAI, DeepSeek, Mistral, Fireworks, Cerebras, MiniMax, "
                             + "Moonshot, Z.AI, Venice & more")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                    Spacer(minLength: 0)
                    StatusPill(
                        text: "\(PostDeployOnboardingCatalog.moreAPIKeyProviders.count)+",
                        color: MoltisTokens.Brand.accent,
                        look: .tinted
                    )
                    Image(systemName: showMoreProviders ? "chevron.up" : "chevron.down")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("onboarding-more-providers")

            if showMoreProviders {
                TextField("Filter providers…", text: $moreSearchText)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()

                ForEach(filteredMoreProviders) { provider in
                    providerRow(provider)
                }
            }

            OnboardingCustomEndpointRow(model: model)
        } header: {
            Text("All Supported Providers")
        }
    }

    private var acpAgentsSection: some View {
        Section {
            ForEach(model.acpAgents) { agent in
                HStack(spacing: MoltisTokens.Space.md) {
                    OnboardingBrandIcon(spec: agent.icon)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            Text(agent.name)
                                .font(.body.weight(.medium))
                            if agent.installed {
                                StatusPill(text: "Ready", color: MoltisTokens.Status.done, look: .tinted)
                            }
                        }
                        Text(agent.subtitle)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xxs)
            }
        } header: {
            Text("ACP Coding Agents")
        } footer: {
            if model.installedACPAgents.isEmpty {
                Text("Moltis supports ACP coding agents (Claude Code, Codex CLI, Gemini CLI, OpenCode). "
                     + "Installed agents appear automatically in Chat and Settings.")
            } else {
                Text("Detected ACP agents are ready in Chat — you can skip LLM API keys "
                     + "if you prefer using an ACP agent.")
            }
        }
    }

    private func providerRow(_ provider: OnboardingLLMProvider) -> some View {
        let isConfigured = model.configuredProviders.contains(provider.serverProviderID)
            || model.configuredProviders.contains(provider.id)
        let isExpanded = expandedProviderID == provider.id

        return VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Button {
                withAnimation(.snappy) {
                    expandedProviderID = isExpanded ? nil : provider.id
                }
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    OnboardingBrandIcon(spec: provider.icon)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            Text(provider.displayName)
                                .font(.body.weight(.medium))
                                .foregroundStyle(.primary)
                            if isConfigured {
                                StatusPill(text: "Configured", color: MoltisTokens.Status.done, look: .tinted)
                            }
                        }
                        Text(provider.subtitle)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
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
                OnboardingProviderInlineForm(
                    model: model,
                    provider: provider,
                    onSaved: { expandedProviderID = nil }
                )
            }
        }
        .padding(.vertical, MoltisTokens.Space.xxs)
    }
}
