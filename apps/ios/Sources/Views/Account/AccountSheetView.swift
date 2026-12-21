import SwiftUI

// MARK: - Raise sheet helper

struct MoltisRaiseSheet {
    let perform: () -> Void
    func callAsFunction() { perform() }
}

private struct MoltisRaiseSheetKey: EnvironmentKey {
    static let defaultValue: MoltisRaiseSheet? = nil
}

extension EnvironmentValues {
    var moltisRaiseSheet: MoltisRaiseSheet? {
        get { self[MoltisRaiseSheetKey.self] }
        set { self[MoltisRaiseSheetKey.self] = newValue }
    }
}

extension View {
    func raisesAccountSheet() -> some View {
        modifier(RaisesAccountSheetModifier())
    }
}

private struct RaisesAccountSheetModifier: ViewModifier {
    @Environment(\.moltisRaiseSheet) private var raiseSheet

    func body(content: Content) -> some View {
        content.onAppear { raiseSheet?() }
    }
}

// MARK: - Account usage summary

struct AccountUsageSummary: Equatable {
    let inputTokens: Int
    let outputTokens: Int
    let estimatedCostUSD: Double?
    let periodLabel: String

    var totalTokens: Int { inputTokens + outputTokens }

    var formattedTokens: String {
        if totalTokens >= 1_000_000 {
            return String(format: "%.1fM tokens", Double(totalTokens) / 1_000_000)
        }
        if totalTokens >= 1_000 {
            return String(format: "%.1fK tokens", Double(totalTokens) / 1_000)
        }
        return "\(totalTokens) tokens"
    }

    var formattedCost: String? {
        guard let cost = estimatedCostUSD else { return nil }
        return String(format: "$%.2f", cost)
    }
}

enum AccountRoute: Hashable {
    case category(GatewaySettingsCategory)
    case appPreferences
    case modelPicker
    case modelProviders
    case codingAgents
    case persona
    case memory
    case usage
    case voiceSettings
    case skills
    case mcpServers
    case heartbeat
    case projects
    case managedSection(GatewaySettingDestination)
    case security
    case servers
    case about
}

// MARK: - Half-height account & persona sheet

struct AccountSheetView<CloudDeployContent: View, PersonaContent: View>: View {
    @Environment(\.dismiss) private var dismiss
    @State private var detent: PresentationDetent = .medium
    @State private var path: [AccountRoute] = []
    @State private var showCloudDeploy = false
    @State private var showQRPairSheet = false

    var usageSummary: AccountUsageSummary?
    var onPairInvitation: ((String) -> Void)?
    @ViewBuilder var cloudDeployDestination: () -> CloudDeployContent
    @ViewBuilder var personaDestination: () -> PersonaContent

    var body: some View {
        NavigationStack(path: $path) {
            AccountSettingsListView(
                isSheet: true,
                usageSummary: usageSummary,
                onOpenPair: { showQRPairSheet = true },
                onClose: { dismiss() },
                onOpenCloudDeploy: { showCloudDeploy = true },
                onNavigate: { route in
                    detent = .large
                    path.append(route)
                }
            )
            .navigationDestination(for: AccountRoute.self) { route in
                AccountRouteDestination(
                    route: route,
                    onNavigate: { next in
                        detent = .large
                        path.append(next)
                    },
                    personaDestination: personaDestination
                )
                .raisesAccountSheet()
            }
        }
        .environment(\.moltisRaiseSheet, MoltisRaiseSheet { detent = .large })
        .presentationDetents([.medium, .large], selection: $detent)
        .presentationDragIndicator(.visible)
        .onChange(of: path) { _, updated in
            if !updated.isEmpty { detent = .large }
        }
        .sheet(isPresented: $showCloudDeploy) {
            cloudDeployDestination()
        }
        .sheet(isPresented: $showQRPairSheet) {
            QuickPairSheet(onSubmitInvitation: { raw in
                showQRPairSheet = false
                onPairInvitation?(raw)
            })
        }
    }
}

// MARK: - Subpage destination router

struct AccountRouteDestination<PersonaContent: View>: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var appLockManager: AppLockManager

    let route: AccountRoute
    var onNavigate: (AccountRoute) -> Void = { _ in }
    @ViewBuilder let personaDestination: () -> PersonaContent

    var body: some View {
        switch route {
        case .category(let category):
            GatewayCategoryView(category: category, onNavigate: onNavigate)
        case .appPreferences:
            AppPreferencesView()
        case .modelPicker:
            ModelPickerView()
                .environmentObject(connectionStore.modelStore)
        case .modelProviders:
            ModelProvidersSettingsView(onNavigate: onNavigate)
                .environmentObject(connectionStore.providerStore)
                .environmentObject(connectionStore.codingAgentStore)
        case .codingAgents:
            CodingAgentsSettingsView()
                .environmentObject(connectionStore.codingAgentStore)
        case .persona:
            personaDestination()
        case .memory:
            MemorySettingsView()
        case .usage:
            UsageCostSettingsView()
        case .voiceSettings:
            VoiceSettingsView()
        case .skills:
            SkillsSettingsView()
        case .mcpServers:
            McpServersSettingsView()
        case .heartbeat:
            HeartbeatSettingsView()
        case .projects:
            ProjectsSettingsView()
        case .managedSection(let destination):
            GatewayManagedSectionView(destination: destination, onNavigate: onNavigate)
        case .security:
            List {
                Toggle("Require \(appLockManager.biometryDisplayName)", isOn: $appLockManager.isEnabled)
                Toggle("Hide Names & Previews", isOn: $appLockManager.hidesNames)
            }
            .navigationTitle("Security")
        case .servers:
            List {
                Section("Saved Gateways") {
                    ServerListView()
                }
            }
            .navigationTitle("Gateways")
        case .about:
            AboutView()
        }
    }
}

struct QuickPairSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var invitationLink = ""
    let onSubmitInvitation: (String) -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section("Pair via Invitation Link") {
                    Text("Scan a Moltis QR code with the Camera app, or paste a moltis-pair:// link below.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    TextField("moltis-pair://...", text: $invitationLink)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    PasteButton(payloadType: String.self) { values in
                        if let first = values.first {
                            invitationLink = first
                        }
                    }
                }
            }
            .navigationTitle("Pair Gateway")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Pair") {
                        onSubmitInvitation(invitationLink)
                    }
                    .disabled(invitationLink.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .presentationDetents([.medium])
    }
}
