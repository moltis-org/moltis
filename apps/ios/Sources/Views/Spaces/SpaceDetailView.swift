import SwiftUI

struct SpaceDetailView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var sessionStore: SessionStore

    let spaceId: String
    var onOpenChat: ((String) -> Void)?

    @State var newTaskTitle = ""
    @State var showCustomizeSheet = false
    @State var showAddMetricSheet = false
    @State var showUpdatePromptSheet = false
    @State var updatePromptText = ""
    @State var presentedChatSessionKey: String?

    var space: SpaceItem? {
        assistantStore.spaces.first { $0.id == spaceId }
    }

    var body: some View {
        Group {
            if let space {
                detailScroll(space)
            } else {
                ContentUnavailableView(
                    "Space unavailable",
                    systemImage: "square.grid.2x2",
                    description: Text("This space may have been removed or is no longer synced.")
                )
            }
        }
        .navigationTitle(space?.title ?? "Space")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if space != nil {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showCustomizeSheet = true
                    } label: {
                        Image(systemName: "slider.horizontal.3")
                    }
                    .accessibilityLabel("Customize space")
                }
            }
        }
        .sheet(isPresented: $showCustomizeSheet) {
            if let space { SpaceCustomizeSheet(space: space) }
        }
        .sheet(isPresented: $showAddMetricSheet) {
            if let space { AddSpaceMetricSheet(spaceId: space.id) }
        }
        .sheet(isPresented: $showUpdatePromptSheet) {
            if let space {
                UpdateSpacePromptSheet(space: space, promptText: $updatePromptText) { prompt in
                    Task {
                        if let key = await assistantStore.openSpaceChat(space: space, prompt: prompt) {
                            await connectionStore.chatStore.sendMessage()
                            openChat(key: key)
                        }
                    }
                }
            }
        }
        .sheet(item: Binding(
            get: { presentedChatSessionKey.map(SpaceChatDestination.init) },
            set: { presentedChatSessionKey = $0?.id }
        )) { _ in
            ChatView().environmentObject(connectionStore.chatStore)
        }
    }

    private func detailScroll(_ space: SpaceItem) -> some View {
        let tint = MoltisTokens.spaceTint(for: space.title)
        return ScrollView {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xl) {
                headerCard(space, tint: tint)
                quickActionsRow(space, tint: tint)
                metricsSection(space, tint: tint)
                checklistSection(space, tint: tint)
                boundCronSection(space, tint: tint)
                projectContextSection(space)
                linkedSessionsSection(space, tint: tint)
            }
            .padding(.horizontal, MoltisTokens.Space.xl)
            .padding(.vertical, MoltisTokens.Space.lg)
        }
        .background(Color(uiColor: .systemGroupedBackground))
    }

    func addChecklistItem(spaceId: String) {
        assistantStore.addChecklistItem(spaceId: spaceId, title: newTaskTitle)
        newTaskTitle = ""
    }

    func openChat(key: String) {
        if let onOpenChat {
            onOpenChat(key)
        } else {
            presentedChatSessionKey = key
        }
    }
}

// MARK: - Detail sections

private extension SpaceDetailView {
    func headerCard(_ space: SpaceItem, tint: Color) -> some View {
        HStack(alignment: .top, spacing: MoltisTokens.Space.lg) {
            Text(space.emoji)
                .font(.system(size: 34))
                .frame(width: 58, height: 58)
                .background(tint.opacity(MoltisTokens.Opacity.tint), in: RoundedRectangle(
                    cornerRadius: MoltisTokens.Radius.sm, style: .continuous
                ))
                .overlay {
                    RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                        .stroke(tint.opacity(MoltisTokens.Opacity.tintBorder), lineWidth: 1)
                }

            VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                Text(space.title).font(.title3.weight(.bold))
                if let subtitle = space.subtitle, !subtitle.isEmpty {
                    Text(subtitle).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                }
                HStack(spacing: MoltisTokens.Space.sm) {
                    ForEach(space.routineContexts) { context in
                        Label(context.title, systemImage: context.systemImage)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(tint)
                            .padding(.horizontal, MoltisTokens.Space.md)
                            .padding(.vertical, MoltisTokens.Space.xs)
                            .background(tint.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(MoltisTokens.Space.xl)
        .background(Color(uiColor: .secondarySystemGroupedBackground))
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
                .stroke(tint.opacity(0.25), lineWidth: 1)
        }
    }

    func quickActionsRow(_ space: SpaceItem, tint: Color) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Button {
                Task { if let key = await assistantStore.openSpaceChat(space: space) { openChat(key: key) } }
            } label: {
                Label("Open Space Chat", systemImage: "bubble.left.and.bubble.right.fill")
                    .font(.subheadline.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, MoltisTokens.Space.lg)
                    .foregroundStyle(.white)
                    .background(tint, in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous))
            }
            .buttonStyle(.plain)

            Button {
                updatePromptText = ""
                showUpdatePromptSheet = true
            } label: {
                Label("Update via Prompt", systemImage: "sparkles")
                    .font(.subheadline.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, MoltisTokens.Space.lg)
                    .foregroundStyle(tint)
                    .background(
                        tint.opacity(MoltisTokens.Opacity.tint),
                        in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                    )
            }
            .buttonStyle(.plain)
        }
    }

    func metricsSection(_ space: SpaceItem, tint: Color) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            HStack {
                Text("Live Metrics").font(.headline)
                Spacer()
                Button { showAddMetricSheet = true } label: {
                    Label("Add", systemImage: "plus")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(tint)
                }
                .buttonStyle(.plain)
            }
            if space.metrics.isEmpty {
                Text("Pin key counters, goals, or status snapshots for this Space.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 130), spacing: MoltisTokens.Space.md)],
                    spacing: MoltisTokens.Space.md
                ) {
                    ForEach(space.metrics) { metric in
                        metricCard(metric, spaceId: space.id, tint: tint)
                    }
                }
            }
        }
    }

    func metricCard(_ metric: SpaceMetric, spaceId: String, tint: Color) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            HStack {
                if let symbol = metric.symbol, !symbol.isEmpty {
                    Image(systemName: symbol).font(.caption).foregroundStyle(tint)
                }
                Text(metric.label).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                Spacer()
            }
            Text(metric.value).font(.title3.weight(.bold)).lineLimit(1)
        }
        .padding(MoltisTokens.Space.lg)
        .background(Color(uiColor: .secondarySystemGroupedBackground))
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous))
        .contextMenu {
            Button(role: .destructive) {
                assistantStore.removeSpaceMetric(spaceId: spaceId, metricId: metric.id)
            } label: {
                Label("Remove Metric", systemImage: "trash")
            }
        }
    }

    func checklistSection(_ space: SpaceItem, tint: Color) -> some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            HStack {
                Text("Checklist").font(.headline)
                Spacer()
                if !space.checklist.isEmpty {
                    Text("\(space.completedChecklistCount)/\(space.checklist.count)")
                        .font(.caption.weight(.semibold).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
            VStack(spacing: 0) {
                ForEach(space.checklist) { item in
                    checklistRow(item, spaceId: space.id, tint: tint)
                    Divider().padding(.leading, 44)
                }
                HStack(spacing: MoltisTokens.Space.md) {
                    Image(systemName: "plus.circle.fill").foregroundStyle(tint)
                    TextField("Add checklist item…", text: $newTaskTitle)
                        .submitLabel(.done)
                        .onSubmit { addChecklistItem(spaceId: space.id) }
                    if !newTaskTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        Button("Add") { addChecklistItem(spaceId: space.id) }
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(tint)
                    }
                }
                .padding(.horizontal, MoltisTokens.Space.lg)
                .padding(.vertical, MoltisTokens.Space.md)
            }
            .background(Color(uiColor: .secondarySystemGroupedBackground))
            .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
        }
    }

    func checklistRow(_ item: SpaceChecklistItem, spaceId: String, tint: Color) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Button {
                withAnimation(.snappy) { assistantStore.toggleChecklistItem(spaceId: spaceId, itemId: item.id) }
            } label: {
                Image(systemName: item.isCompleted ? "checkmark.circle.fill" : "circle")
                    .font(.title3).foregroundStyle(item.isCompleted ? tint : .secondary)
            }
            .buttonStyle(.plain)

            Text(item.title)
                .font(.body).strikethrough(item.isCompleted)
                .foregroundStyle(item.isCompleted ? .secondary : .primary)
                .frame(maxWidth: .infinity, alignment: .leading)

            Button {
                withAnimation(.snappy) { assistantStore.removeChecklistItem(spaceId: spaceId, itemId: item.id) }
            } label: {
                Image(systemName: "xmark").font(.caption).foregroundStyle(.tertiary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Delete checklist item")
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.md)
    }

    func boundCronSection(_ space: SpaceItem, tint: Color) -> some View {
        let boundJob = assistantStore.cronJobs.first { $0.id == space.boundCronId }
        return VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Text("Bound Routine").font(.headline)
            HStack {
                if let job = boundJob {
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        Text(job.name).font(.subheadline.weight(.semibold))
                        Text(job.enabled ? "Active · \(job.scheduleBadge)" : "Paused · \(job.scheduleBadge)")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button { Task { await assistantStore.runCron(id: job.id) } } label: {
                        Label("Run", systemImage: "play.fill")
                            .font(.caption.weight(.semibold))
                            .padding(.horizontal, MoltisTokens.Space.lg).padding(.vertical, MoltisTokens.Space.sm)
                            .background(tint.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                            .foregroundStyle(tint)
                    }
                    .buttonStyle(.plain)
                    .disabled(assistantStore.actionInFlight.contains("cron-run-\(job.id)"))
                } else {
                    Label("No scheduled cron bound yet", systemImage: "clock.badge.questionmark")
                        .font(.subheadline).foregroundStyle(.secondary)
                    Spacer()
                    Button("Bind") { showCustomizeSheet = true }
                        .font(.subheadline.weight(.semibold)).foregroundStyle(tint)
                }
            }
            .padding(MoltisTokens.Space.lg)
            .background(Color(uiColor: .secondarySystemGroupedBackground))
            .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
        }
    }

    @ViewBuilder
    func projectContextSection(_ space: SpaceItem) -> some View {
        if space.directory != nil || space.systemPrompt != nil {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                Text("Project Context").font(.headline)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                    if let directory = space.directory {
                        Label(directory, systemImage: "folder").font(.caption.monospaced()).foregroundStyle(.secondary)
                    }
                    if let prompt = space.systemPrompt { Text(prompt).font(.subheadline) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(MoltisTokens.Space.lg)
                .background(Color(uiColor: .secondarySystemGroupedBackground))
                .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
            }
        }
    }

    func linkedSessionsSection(_ space: SpaceItem, tint: Color) -> some View {
        let linked = sessionStore.sessions.filter {
            $0.projectId == space.id || space.linkedSessionKeys.contains($0.key)
        }
        return VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            Text("Linked Chats").font(.headline)
            if linked.isEmpty {
                Text("Start a chat in this Space to keep conversations and prompts grouped together.")
                    .font(.subheadline).foregroundStyle(.secondary).padding(MoltisTokens.Space.lg)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(uiColor: .secondarySystemGroupedBackground))
                    .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
            } else {
                VStack(spacing: 0) {
                    ForEach(linked) { session in
                        linkedSessionRow(session, tint: tint)
                        if session.id != linked.last?.id { Divider().padding(.leading, 44) }
                    }
                }
                .background(Color(uiColor: .secondarySystemGroupedBackground))
                .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
            }
        }
    }

    func linkedSessionRow(_ session: ChatSession, tint: Color) -> some View {
        Button {
            Task {
                await connectionStore.chatStore.switchSession(key: session.key)
                openChat(key: session.key)
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.md) {
                Image(systemName: "bubble.left.fill").foregroundStyle(tint)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(session.title).font(.subheadline.weight(.medium)).foregroundStyle(.primary).lineLimit(1)
                    if let preview = session.preview, !preview.isEmpty {
                        Text(preview).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                Spacer()
                Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
            }
            .padding(MoltisTokens.Space.lg)
        }
        .buttonStyle(.plain)
    }
}

private struct SpaceChatDestination: Identifiable {
    let id: String
}
