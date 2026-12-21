import SwiftUI

struct HistoryScan: Decodable {
    struct Archive: Decodable, Identifiable {
        let source: String
        let title: String
        let count: Int?
        var id: String { source }
    }

    let sources: [Archive]
}

struct HistoryImportView: View {
    private struct Report: Decodable {
        let imported: Int
        let skipped: Int
        let failed: Int
        let memories: Int
        let memoryErrors: Int
    }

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
                    Toggle("Build memory from my messages", isOn: $memory)
                } footer: {
                    Text(memory
                         ? "Short personal excerpts are saved separately and may be sent to your embedding provider."
                         : "Copy chats from the connected server. Existing conversations stay unchanged.")
                }
                Section("On \(connection.server?.name ?? "this server")") {
                    if loading {
                        ProgressView("Looking for chats…")
                    } else if sources.isEmpty && error == nil {
                        Text("No conversation archives found.")
                    }
                    ForEach(sources) { item in
                        VStack(alignment: .leading, spacing: 6) {
                            if let count = item.count {
                                Button {
                                    Task { await copy(item) }
                                } label: {
                                    HStack {
                                        Label("Import from \(item.title)", systemImage: "square.and.arrow.down")
                                        Spacer()
                                        if running == item.id { ProgressView() } else { Text("\(count)") }
                                    }
                                }
                            } else {
                                Text("\(item.title) is unavailable")
                            }
                            if let summary = reports[item.id] {
                                Text(summary).font(.footnote).foregroundStyle(.secondary)
                            }
                        }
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
            reports[item.id] = "\(result.imported) imported · \(result.skipped) skipped · \(result.failed) failed"
                + (memory ? " · \(result.memories) notes · \(result.memoryErrors) note errors" : "")
            await connection.sessionStore.loadSessions()
        } catch { self.error = error.localizedDescription }
    }
}
