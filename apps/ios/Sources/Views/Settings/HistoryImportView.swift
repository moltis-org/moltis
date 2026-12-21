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
    @Environment(\.dynamicTypeSize) private var typeSize
    @EnvironmentObject private var connection: ConnectionStore
    @Environment(\.dismiss) private var dismiss
    @State private var sources: [HistoryScan.Archive] = []
    @State private var loading = true
    @State private var archive: HistoryScan.Archive?
    @State private var review = HistoryReview()
    @State private var notice: String?
    @State private var running: String?
    @State private var reports: [String: String] = [:]
    @State private var error: String?
    let serverID: UUID

    private var heading: String {
        guard archive != nil else { return "Import conversations" }
        return review.ideas.isEmpty ? "Review chats" : "Memories"
    }

    var body: some View {
        NavigationStack {
            Form {
                if let error { Text(error).foregroundStyle(.red) }
                if let archive {
                    if review.ideas.isEmpty {
                        options(archive)
                    } else {
                        memories
                        if typeSize.isAccessibilitySize { memoryActions }
                    }
                } else {
                    Section("From \(connection.server?.name ?? "this server")") {
                        if loading {
                            ProgressView("Looking for chats…")
                        } else if sources.isEmpty && error == nil {
                            Text("No conversation archives found.")
                        }
                        ForEach(sources) { item in archiveRow(item) }
                    }
                    Text("Review chats before copying them. Your originals and existing chats stay unchanged.")
                        .font(.footnote).foregroundStyle(.secondary).listRowBackground(Color.clear)
                }
            }
            .safeAreaInset(edge: .bottom) {
                if !review.ideas.isEmpty && !typeSize.isAccessibilitySize { memoryActions }
            }
            .disabled(running != nil)
            .navigationTitle(heading)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if archive != nil {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Sources", systemImage: "chevron.left") { reset() }.disabled(running != nil)
                    }
                }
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

                if item.count != nil {
                    Button("Review") { archive = item }
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                    .font(.subheadline.weight(.semibold))
                    .fixedSize(horizontal: true, vertical: false)
                    .accessibilityLabel("Review chats from \(item.title)")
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

    private func reset() {
        archive = nil
        review = HistoryReview()
        error = nil
        notice = nil
    }

    @ViewBuilder
    private func options(_ item: HistoryScan.Archive) -> some View {
        Section {
            HStack(spacing: 12) {
                OnboardingBrandIcon(spec: item.icon, size: 40)
                VStack(alignment: .leading) {
                    Text(item.title).font(.headline)
                    Text(item.subtitle).font(.subheadline).foregroundStyle(.secondary)
                }
            }
            Picker("Import", selection: $review.scope) {
                ForEach(HistoryReview.Scope.allCases, id: \.self) { scope in
                    Text(scope.rawValue).tag(scope)
                }
            }
            .onChange(of: review.scope) { _, scope in
                if scope == .chosen && review.chats.isEmpty { Task { await preview(item) } }
            }
            Toggle(isOn: $review.suggest) {
                Label("Suggest memories", systemImage: "brain").tint(.purple)
            }
        } footer: {
            if review.suggest {
                Text("Review suggestions from your own messages after import. Only details you approve are saved.")
            } else if review.scope == .recent {
                Text("Chats without dates are skipped.")
            }
        }
        if review.scope == .chosen { choices(item) }
        Section {
            if running == "import" {
                ProgressView("Importing…")
            } else {
                Button(review.scope == .chosen ? "Import selected (\(review.picked.count))" : "Import conversations") {
                    Task { await copy(item) }
                }
                .disabled(review.scope == .chosen && (review.picked.isEmpty || review.picked.count > 1024))
            }
        }
    }

    private func choices(_ item: HistoryScan.Archive) -> some View {
        Section {
            ForEach(review.chats) { chat in
                Button {
                    if !review.picked.insert(chat.id).inserted { review.picked.remove(chat.id) }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: review.picked.contains(chat.id) ? "checkmark.circle.fill" : "circle")
                        VStack(alignment: .leading, spacing: 3) {
                            Text(chat.title).foregroundStyle(.primary)
                            Text(chat.detail).font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(review.picked.contains(chat.id) ? .isSelected : [])
            }
            if running == "preview" {
                ProgressView("Looking for chats…")
            } else if let next = review.next {
                Button("Show more chats") { Task { await preview(item, after: next) } }
            }
            if review.unavailable > 0 { Text("\(review.unavailable) empty or unreadable").foregroundStyle(.secondary) }
        } header: {
            HStack {
                Text("Conversations")
                Spacer()
                Button("Refresh") { Task { await preview(item) } }
            }
        }
    }
}

private extension HistoryImportView {
    @ViewBuilder
    var memories: some View {
        let visible = review.visibleIDs
        Section {
            let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout()) : AnyLayout(HStackLayout())
            layout {
                Menu {
                    Picker("Show memories", selection: $review.filter) {
                        ForEach(review.filters, id: \.self) { filter in
                            Text("\(filter.title) (\(review.matching(filter).count))").tag(filter)
                        }
                    }
                } label: {
                    Label("\(review.filter.title) (\(review.matching(review.filter).count))",
                          systemImage: "line.3.horizontal.decrease.circle")
                }
                .buttonStyle(.borderless)
                Spacer()
                Button(review.pageSelected ? "Clear page" : "Select page") {
                    review.toggleApproval(ids: visible)
                }
                .buttonStyle(.borderless)
                .disabled(visible.isEmpty)
            }
            .font(.subheadline.weight(.semibold))
            if visible.isEmpty {
                Button("No selection yet. Show all memories") { review.filter = .all }
            }
            ForEach($review.ideas) { $idea in
                if visible.contains(idea.id) { memoryRow($idea) }
            }
        } header: {
            Text("\(review.approvals.count) of \(review.ideas.count) selected")
        } footer: {
            Text("Tap text to edit. Saved text may go to your embedding provider.")
        }
    }

    private func memoryRow(_ binding: Binding<MemoryProposal>) -> some View {
        let idea = binding.wrappedValue
        return HStack(spacing: 12) {
            Button {
                review.toggleApproval(ids: [idea.id])
            } label: {
                Image(systemName: idea.approved ? "checkmark.circle.fill" : "circle")
                    .font(.title2).frame(minWidth: 32, minHeight: 44)
                    .foregroundStyle(idea.approved ? Color.accentColor : Color.secondary)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel("Remember \(idea.text)")
            .accessibilityAddTraits(idea.approved ? .isSelected : [])
            VStack(alignment: .leading, spacing: 4) {
                TextField("Memory", text: binding.text, axis: .vertical)
                Text([idea.category, idea.title == idea.text ? nil : idea.title,
                      idea.mentions > 1 ? "\(idea.mentions) mentions" : nil]
                    .compactMap { $0 }.joined(separator: " · "))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(2)
            }
        }
    }

    private var memoryActions: some View {
        let selected = review.approvals.count
        return VStack(spacing: 8) {
            if let notice { Text(notice).font(.footnote).foregroundStyle(.secondary) }
            if review.pageCount > 1 {
                HStack {
                    Button("Previous page", systemImage: "chevron.left") { review.movePage(-1) }
                        .disabled(review.page == 0)
                    Text("Page \(review.page + 1) of \(review.pageCount)")
                        .font(.subheadline.monospacedDigit()).frame(maxWidth: .infinity)
                    Button("Next page", systemImage: "chevron.right") { review.movePage(1) }
                        .disabled(review.page + 1 >= review.pageCount)
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.bordered)
            }
            let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout()) : AnyLayout(HStackLayout())
            layout {
                Button("Skip remaining") { reset() }
                Spacer()
                if running == "save" {
                    ProgressView("Saving…")
                } else {
                    Button("Save selected (\(selected))") { Task { await save() } }
                        .buttonStyle(.borderedProminent)
                        .disabled(selected == 0)
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 10)
        .background(.regularMaterial)
    }
}

private extension HistoryImportView {
    func preview(_ item: HistoryScan.Archive, after: String? = nil) async {
        guard running == nil, archive?.id == item.id else { return }
        running = "preview"
        error = nil
        defer { running = nil }
        var params = ["source": AnyCodable(item.source)]
        if let after { params["after"] = AnyCodable(after) }
        do {
            let page: HistoryReview.Page = try await request("history.preview", params: params)
            if after == nil {
                review.chats = []
                review.picked = []
                review.unavailable = 0
            }
            review.chats += page.chats
            review.unavailable += page.failed + page.skipped
            review.next = page.next
        } catch { self.error = error.localizedDescription }
    }

    func copy(_ item: HistoryScan.Archive) async {
        guard running == nil, archive?.id == item.id else { return }
        running = "import"
        error = nil
        defer { running = nil }
        do {
            let result: HistoryReview.Report = try await request("history.import", params: [
                "source": AnyCodable(item.source), "memory": AnyCodable(false), "review": AnyCodable(review.options)
            ])
            reports[item.id] = result.summary
            review.ideas = (result.suggestions ?? []).sorted { $0.category < $1.category }
            if review.ideas.isEmpty {
                if review.suggest { reports[item.id] = result.summary + " · No new suggestions" }
                reset()
            } else {
                notice = item.title + " · " + result.summary
                if result.limited == true { notice? += " · First 64 suggestions. Choose fewer chats to see more." }
            }
            await connection.sessionStore.loadSessions()
        } catch { self.error = error.localizedDescription }
    }

    func save() async {
        guard let archive, running == nil, !review.approvals.isEmpty else { return }
        running = "save"
        error = nil
        defer { running = nil }
        do {
            let result: HistoryReview.Report = try await request("history.remember", params: [
                "items": AnyCodable(review.approvals)
            ])
            let message = "\(result.memories) saved · \(result.skipped) already saved"
            reports[archive.id] = (reports[archive.id] ?? "") + " · " + message
            notice = message
            if result.memoryErrors > 0 {
                error = "\(result.memoryErrors) memories could not be saved. Review and retry."
                return
            }
            review.ideas.removeAll(where: \.approved)
            review.filter = .all
            if review.ideas.isEmpty { reset() }
        } catch { self.error = error.localizedDescription }
    }
}
