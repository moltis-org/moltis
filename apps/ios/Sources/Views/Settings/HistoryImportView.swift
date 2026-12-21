import SwiftUI

struct HistoryScan: Decodable {
    struct Archive: Decodable, Identifiable {
        let source: String
        let title: String
        let count: Int?
        var id: String { source }

        var icon: OnboardingBrandIconSpec {
            switch source {
            case "codex":
                .init(assetName: "brand-codex", fallbackSymbol: "terminal", hexColor: 0x2684F5)
            case "claude":
                .init(assetName: "brand-claude-code", fallbackSymbol: "asterisk", hexColor: 0xD46943)
            case "hermes":
                .init(assetName: "brand-hermes", fallbackSymbol: "paperplane.fill", hexColor: 0xB88123)
            case "openclaw":
                .init(assetName: "brand-openclaw", fallbackSymbol: "pawprint.fill", hexColor: 0xEA424F)
            default:
                .init(assetName: nil, fallbackSymbol: "archivebox.fill", hexColor: 0x7B8597)
            }
        }

        var subtitle: String {
            guard let count else { return "Unavailable" }
            return count == 1 ? "1 chat" : "\(count.formatted()) chats"
        }
    }

    let sources: [Archive]
}

struct HistoryImportView: View {
    struct Report: Decodable {
        let imported: Int
        let skipped: Int
        let failed: Int
        let memories: Int
        let memoryErrors: Int

        var summary: String {
            var parts = ["\(imported) imported"]
            if skipped > 0 { parts.append("\(skipped) skipped") }
            if failed > 0 { parts.append("\(failed) failed") }
            if memories > 0 { parts.append(memories == 1 ? "1 note" : "\(memories) notes") }
            if memoryErrors > 0 { parts.append(memoryErrors == 1 ? "1 note error" : "\(memoryErrors) note errors") }
            return parts.joined(separator: " · ")
        }
    }

    @Environment(\.dynamicTypeSize) private var typeSize
    @EnvironmentObject private var connection: ConnectionStore
    @Environment(\.dismiss) private var dismiss
    @State private var sources: [HistoryScan.Archive] = []
    @State private var loading = true
    @State private var memory = false
    @State private var running: String?
    @State private var reports: [String: String] = [:]
    @State private var error: String?
    let serverID: UUID

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Toggle(isOn: $memory) {
                        HStack(spacing: 12) {
                            OnboardingBrandIcon(
                                spec: .init(assetName: nil, fallbackSymbol: "brain", hexColor: 0x9962EB),
                                size: 40
                            )
                            Text("Build memory")
                        }
                    }
                } footer: {
                    Text(memory
                         ? "Short personal excerpts are saved separately and may be sent to your embedding provider."
                         : "Save excerpts from your messages to personalize future chats.")
                }
                Section("From \(connection.server?.name ?? "this server")") {
                    if loading {
                        ProgressView("Looking for chats…")
                    } else if sources.isEmpty && error == nil {
                        Text("No conversation archives found.")
                    }
                    ForEach(sources) { item in
                        archiveRow(item)
                    }
                }
                if let error { Text(error).foregroundStyle(.red) }
            }
            .disabled(running != nil)
            .navigationTitle("Import conversations")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }.disabled(running != nil)
                }
            }
        }
        .interactiveDismissDisabled(running != nil)
        .task {
            defer { loading = false }
            do {
                let scan: HistoryScan = try await request("history.scan")
                sources = scan.sources
            } catch { self.error = error.localizedDescription }
        }
    }

    private func archiveRow(_ item: HistoryScan.Archive) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10))
            : AnyLayout(HStackLayout(spacing: 12))
        return HStack(alignment: .center, spacing: 12) {
            OnboardingBrandIcon(spec: item.icon, size: 40)
            layout {
                VStack(alignment: .leading, spacing: 3) {
                    Text(item.title).font(.body.weight(.medium))
                    Text(reports[item.id] ?? item.subtitle)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)

                if running == item.id {
                    ProgressView().accessibilityLabel("Importing from \(item.title)")
                } else if item.count != nil {
                    Button("Import") {
                        Task { await copy(item) }
                    }
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                    .font(.subheadline.weight(.semibold))
                    .fixedSize(horizontal: true, vertical: false)
                    .accessibilityLabel("Import from \(item.title)")
                }
            }
        }
        .padding(.vertical, 4)
    }

    private func request<T: Decodable>(_ method: String, params: [String: AnyCodable]? = nil) async throws -> T {
        guard connection.server?.id == serverID else { throw CancellationError() }
        let response = try await connection.wsClient.send(method: method, params: params)
        guard connection.server?.id == serverID else { throw CancellationError() }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try decoder.decode(T.self, from: JSONEncoder().encode(response.payload))
    }

    private func copy(_ item: HistoryScan.Archive) async {
        guard running == nil else { return }
        running = item.id
        error = nil
        defer { running = nil }
        do {
            let result: Report = try await request("history.import", params: [
                "source": AnyCodable(item.source), "memory": AnyCodable(memory)
            ])
            reports[item.id] = result.summary
            await connection.sessionStore.loadSessions()
        } catch { self.error = error.localizedDescription }
    }
}
