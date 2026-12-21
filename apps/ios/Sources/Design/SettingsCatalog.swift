import SwiftUI

enum GatewaySettingsCategory: String, CaseIterable, Identifiable {
    case assistant, channels, tools, automation, security, system

    var id: Self { self }

    var title: String {
        switch self {
        case .assistant: "Assistant & Models"
        case .channels: "Channels & Voice"
        case .tools: "Tools & Integrations"
        case .automation: "Automation"
        case .security: "Security & Access"
        case .system: "System & Data"
        }
    }

    var symbol: String {
        switch self {
        case .assistant: "sparkles"
        case .channels: "bubble.left.and.bubble.right.fill"
        case .tools: "wrench.and.screwdriver.fill"
        case .automation: "bolt.fill"
        case .security: "shield.lefthalf.filled"
        case .system: "server.rack"
        }
    }

    var tint: Color {
        switch self {
        case .assistant: MoltisTokens.adaptive(light: 0x854BD6, dark: 0x9958E6)
        case .channels: MoltisTokens.adaptive(light: 0x147CE5, dark: 0x2388EE)
        case .tools: MoltisTokens.adaptive(light: 0xD77010, dark: 0xE47C1C)
        case .automation: MoltisTokens.Status.done
        case .security: MoltisTokens.adaptive(light: 0x3068D7, dark: 0x437AE3)
        case .system: MoltisTokens.Status.unknown
        }
    }
}

#if DEBUG
/// Design examples only. No gateway, credentials or persistence are involved.
struct SettingsCatalog: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var query = ""
    var onboarding = false

    var body: some View {
        NavigationStack {
            List {
                if query.isEmpty {
                    Section {
                        SettingsRowLabel(
                            title: "Atlas", symbol: "server.rack", color: MoltisTokens.Brand.digitalOcean,
                            subtitle: "Online · DigitalOcean · NYC3"
                        )
                    }
                    if onboarding {
                        BannerCard(
                            symbol: "key.fill", title: "Connect a model provider",
                            message: "Atlas is online. Add an API key so it can reply to your messages."
                        )
                        .listRowInsets(EdgeInsets())
                        .listRowBackground(Color.clear)
                    } else {
                        pins
                    }
                    Section("Atlas · Gateway settings") {
                        ForEach(GatewaySettingsCategory.allCases) { category in
                            NavigationLink(value: category) {
                                SettingsRowLabel(
                                    title: category.title, detail: onboarding ? nil : category.summary,
                                    symbol: category.symbol, color: category.tint
                                )
                            }
                        }
                    }
                    Section("This iPhone") {
                        SettingsRowLabel(
                            title: "App Preferences", symbol: "iphone", color: .indigo,
                            subtitle: "Alerts, appearance, Face ID & more"
                        )
                    }
                } else {
                    ForEach(GatewaySettingsCategory.allCases) { category in
                        let matches = category.examples.filter { $0.title.localizedCaseInsensitiveContains(query) }
                        if !matches.isEmpty {
                            Section(category.title) {
                                ForEach(matches) { item in
                                    NavigationLink(value: category) { item.label(tint: category.tint) }
                                }
                            }
                        }
                    }
                }
            }
            .navigationTitle("Settings")
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
            .navigationDestination(for: GatewaySettingsCategory.self) { category in
                List {
                    Section("Atlas · DigitalOcean") {
                        ForEach(category.examples) { item in item.label(tint: category.tint) }
                    }
                }
                .navigationTitle(category.title)
            }
        }
    }

    private var pins: some View {
        Section("Pinned") {
            let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout()) : AnyLayout(HStackLayout())
            layout {
                SettingsPinLabel(
                    title: "Default Model", value: "Sonnet 4.6", symbol: "sparkles", tint: .purple
                )
                SettingsPinLabel(
                    title: "Next Run", value: "10:00 AM", symbol: "calendar", tint: MoltisTokens.StatusInk.done
                )
            }
            .listRowInsets(EdgeInsets())
            .listRowBackground(Color.clear)
        }
    }
}

private struct ExampleSetting: Identifiable {
    let title: String
    let symbol: String
    let value: String?
    var id: String { title }

    init(_ title: String, _ symbol: String, _ value: String? = nil) {
        self.title = title
        self.symbol = symbol
        self.value = value
    }

    func label(tint: Color) -> some View {
        SettingsRowLabel(title: title, detail: value, symbol: symbol, color: tint)
    }
}

private extension GatewaySettingsCategory {
    var summary: String {
        switch self {
        case .assistant: "2 agents"
        case .channels: "2 online"
        case .tools: "18 tools"
        case .automation: "3 jobs"
        case .security: "2 passkeys"
        case .system: "Healthy"
        }
    }

    var examples: [ExampleSetting] {
        switch self {
        case .assistant: [
            .init("Default Model", "sparkles", "Sonnet 4.6"),
            .init("Model Providers", "key.fill", "ChatGPT +2"),
            .init("Coding Agents", "terminal.fill", "2 ready"),
            .init("Agents", "person.2.fill", "2"),
            .init("Persona", "signature", "Atlas"),
            .init("Memory", "brain.head.profile", "On"),
            .init("User Profile", "person.crop.circle.fill", "Alex"),
            .init("Usage & Cost", "chart.bar.fill", "$4.28")
        ]
        case .channels: [
            .init("Messaging", "paperplane.fill", "2 online"),
            .init("Voice", "waveform", "System"),
            .init("Phone", "phone.fill", "Set up"),
            .init("Notifications", "bell.fill")
        ]
        case .tools: [
            .init("Tools", "wrench.and.screwdriver.fill", "18"),
            .init("Skills", "wand.and.stars", "6 installed"),
            .init("Connectors", "link", "1 linked"),
            .init("MCP Servers", "puzzlepiece.extension.fill", "2 online"),
            .init("Tool Approvals", "shield.lefthalf.filled", "Ask first"),
            .init("Sandboxes", "shippingbox.fill", "Docker")
        ]
        case .automation: [
            .init("Scheduled Jobs", "calendar", "3"),
            .init("Heartbeat", "heart.text.square.fill", "Every 30 min"),
            .init("Webhooks", "globe", "2 active"),
            .init("Hooks", "arrow.triangle.branch", "1 enabled"),
            .init("Run History", "clock.arrow.circlepath", "7:00 AM")
        ]
        case .security: [
            .init("Authentication", "person.badge.key.fill", "2 passkeys"),
            .init("Encryption", "lock.fill", "Vault locked"),
            .init("Remote Access", "network", "Tailscale"),
            .init("SSH", "terminal.fill", "2 keys"),
            .init("Network Audit", "waveform.path.ecg"),
            .init("Sandboxes", "shippingbox.fill", "Docker")
        ]
        case .system: [
            .init("Monitoring", "chart.bar.fill", "Healthy"),
            .init("Projects", "folder.fill", "3"),
            .init("Files", "doc.text.fill"),
            .init("Imports", "square.and.arrow.down.fill"),
            .init("Nodes", "desktopcomputer", "1 connected"),
            .init("Environment", "curlybraces", "4 variables"),
            .init("Configuration", "slider.horizontal.3", "moltis.toml"),
            .init("Logs", "list.bullet.rectangle.fill"),
            .init("Terminal", "terminal.fill"),
            .init("Instrumentation", "waveform.path.ecg"),
            .init("GraphQL", "network", "On")
        ]
        }
    }
}

#Preview("Everyday settings") { SettingsCatalog() }
#Preview("New gateway") { SettingsCatalog(onboarding: true) }
#Preview("Large text") { SettingsCatalog().dynamicTypeSize(.accessibility3).preferredColorScheme(.dark) }
#endif
