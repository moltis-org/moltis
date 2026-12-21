import SwiftUI

struct SpacesTabView: View {
    @EnvironmentObject private var assistantStore: AssistantStore
    @EnvironmentObject private var connectionStore: ConnectionStore
    @EnvironmentObject private var sessionStore: SessionStore

    var onOpenChat: ((String) -> Void)?

    @State private var showCreateSheet = false
    @State private var promptTargetSpace: SpaceItem?
    @State private var updatePromptText = ""
    @State private var presentedChatKey: String?

    init(onOpenChat: ((String) -> Void)? = nil) {
        self.onOpenChat = onOpenChat
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xl) {
                    routineFilterBar

                    if assistantStore.filteredSpaces.isEmpty {
                        emptySpacesCard
                    } else {
                        LazyVStack(spacing: MoltisTokens.Space.lg) {
                            ForEach(assistantStore.filteredSpaces) { space in
                                SpaceDashboardCard(
                                    space: space,
                                    boundCron: assistantStore.cronJobs.first { $0.id == space.boundCronId },
                                    onToggleChecklist: { itemId in
                                        withAnimation(.snappy) {
                                            assistantStore.toggleChecklistItem(spaceId: space.id, itemId: itemId)
                                        }
                                    },
                                    onOpenChat: {
                                        Task {
                                            if let key = await assistantStore.openSpaceChat(space: space) {
                                                routeToChat(key: key)
                                            }
                                        }
                                    },
                                    onUpdateViaPrompt: {
                                        updatePromptText = ""
                                        promptTargetSpace = space
                                    },
                                    onNavigateDetail: onOpenChat
                                )
                            }
                        }
                    }
                }
                .padding(.horizontal, MoltisTokens.Space.xl)
                .padding(.vertical, MoltisTokens.Space.lg)
            }
            .background(Color(uiColor: .systemGroupedBackground))
            .navigationTitle("Spaces")
            .refreshable {
                await assistantStore.refreshSpaces()
                await assistantStore.refreshRoutines()
            }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { showCreateSheet = true } label: {
                        Image(systemName: "plus").font(.headline)
                    }
                    .accessibilityLabel("Create space by chatting")
                }
            }
            .sheet(isPresented: $showCreateSheet) {
                CreateSpaceByChattingSheet { sessionKey in
                    if let sessionKey { routeToChat(key: sessionKey) }
                }
            }
            .sheet(item: $promptTargetSpace) { space in
                UpdateSpacePromptSheet(space: space, promptText: $updatePromptText) { prompt in
                    Task {
                        if let key = await assistantStore.openSpaceChat(space: space, prompt: prompt) {
                            await connectionStore.chatStore.sendMessage()
                            routeToChat(key: key)
                        }
                    }
                }
            }
            .sheet(item: Binding(
                get: { presentedChatKey.map(SpacesChatRoute.init) },
                set: { presentedChatKey = $0?.id }
            )) { _ in
                ChatView().environmentObject(connectionStore.chatStore)
            }
            .task {
                if assistantStore.spaces.isEmpty {
                    await assistantStore.refreshSpaces()
                }
            }
        }
    }

    private var routineFilterBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: MoltisTokens.Space.md) {
                ForEach(SpaceRoutineContext.allCases) { context in
                    let selected = assistantStore.selectedRoutineFilter == context
                    Button {
                        withAnimation(.snappy(duration: MoltisTokens.Motion.push)) {
                            assistantStore.selectedRoutineFilter = context
                        }
                    } label: {
                        Label(context.title, systemImage: context.systemImage)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(selected ? .white : .primary)
                            .padding(.horizontal, MoltisTokens.Space.lg)
                            .padding(.vertical, MoltisTokens.Space.md)
                            .background {
                                if selected {
                                    Capsule().fill(MoltisTokens.Brand.accent)
                                } else {
                                    Capsule().fill(Color(uiColor: .secondarySystemGroupedBackground))
                                }
                            }
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.vertical, MoltisTokens.Space.xxs)
        }
    }

    private var emptySpacesCard: some View {
        VStack(spacing: MoltisTokens.Space.lg) {
            Image(systemName: "sparkles.rectangle.stack")
                .font(.system(size: 38))
                .foregroundStyle(MoltisTokens.Brand.accent)

            VStack(spacing: MoltisTokens.Space.xs) {
                Text(
                    assistantStore.selectedRoutineFilter == .all
                        ? "Create your first Living Space"
                        : "No \(assistantStore.selectedRoutineFilter.title) Spaces yet"
                )
                .font(.headline)
                Text(
                    "Spaces turn your projects, trips, and daily routines into live dashboards "
                        + "with metrics, checklists, and dedicated chats."
                )
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            }

            Button { showCreateSheet = true } label: {
                Label("Create Space by Chatting", systemImage: "plus.bubble.fill")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, MoltisTokens.Space.xl)
                    .padding(.vertical, MoltisTokens.Space.lg)
                    .background(MoltisTokens.Brand.accent, in: Capsule())
            }
            .buttonStyle(.plain)
        }
        .frame(maxWidth: .infinity)
        .padding(MoltisTokens.Space.xxxl)
        .background(Color(uiColor: .secondarySystemGroupedBackground))
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous))
    }

    private func routeToChat(key: String) {
        if let onOpenChat {
            onOpenChat(key)
        } else {
            presentedChatKey = key
        }
    }
}

private struct SpacesChatRoute: Identifiable {
    let id: String
}

// MARK: - Space dashboard card

private struct SpaceDashboardCard: View {
    let space: SpaceItem
    let boundCron: CronJobItem?
    let onToggleChecklist: (UUID) -> Void
    let onOpenChat: () -> Void
    let onUpdateViaPrompt: () -> Void
    let onNavigateDetail: ((String) -> Void)?

    private var tint: Color {
        MoltisTokens.spaceTint(for: space.title)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
            headerLink
            if !space.metrics.isEmpty { metricsRow }
            if !space.checklist.isEmpty { checklistPreview }
            actionButtons
        }
        .padding(MoltisTokens.Space.xl)
        .background(Color(uiColor: .secondarySystemGroupedBackground))
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
                .stroke(tint.opacity(0.22), lineWidth: 1)
        }
    }

    private var headerLink: some View {
        NavigationLink {
            SpaceDetailView(spaceId: space.id, onOpenChat: onNavigateDetail)
        } label: {
            HStack(alignment: .top, spacing: MoltisTokens.Space.lg) {
                Text(space.emoji)
                    .font(.title2)
                    .frame(width: 44, height: 44)
                    .background(tint.opacity(MoltisTokens.Opacity.tint), in: RoundedRectangle(
                        cornerRadius: MoltisTokens.Radius.sm, style: .continuous
                    ))

                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text(space.title).font(.headline).foregroundStyle(.primary).lineLimit(1)
                        Spacer()
                        syncBadge
                    }
                    if let subtitle = space.subtitle, !subtitle.isEmpty {
                        Text(subtitle).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                }

                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tertiary)
                    .padding(.top, MoltisTokens.Space.xs)
            }
        }
        .buttonStyle(.plain)
    }

    private var metricsRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: MoltisTokens.Space.md) {
                ForEach(space.metrics) { metric in
                    HStack(spacing: MoltisTokens.Space.sm) {
                        if let symbol = metric.symbol, !symbol.isEmpty {
                            Image(systemName: symbol).font(.caption).foregroundStyle(tint)
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(metric.value).font(.subheadline.weight(.bold)).foregroundStyle(.primary)
                            Text(metric.label).font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal, MoltisTokens.Space.lg)
                    .padding(.vertical, MoltisTokens.Space.md)
                    .background(
                        tint.opacity(0.08),
                        in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                    )
                }
            }
        }
    }

    private var checklistPreview: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            ForEach(space.checklist.prefix(3)) { item in
                Button { onToggleChecklist(item.id) } label: {
                    HStack(spacing: MoltisTokens.Space.md) {
                        Image(systemName: item.isCompleted ? "checkmark.circle.fill" : "circle")
                            .font(.subheadline)
                            .foregroundStyle(item.isCompleted ? tint : .secondary)
                        Text(item.title)
                            .font(.subheadline)
                            .strikethrough(item.isCompleted)
                            .foregroundStyle(item.isCompleted ? .secondary : .primary)
                            .lineLimit(1)
                        Spacer()
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            if space.checklist.count > 3 {
                Text("+\(space.checklist.count - 3) more in Space")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var actionButtons: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Button(action: onOpenChat) {
                Label("Open Space Chat", systemImage: "bubble.left.fill")
                    .font(.caption.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, MoltisTokens.Space.md)
                    .foregroundStyle(.white)
                    .background(
                        tint,
                        in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                    )
            }
            .buttonStyle(.plain)

            Button(action: onUpdateViaPrompt) {
                Label("Update via Prompt", systemImage: "sparkles")
                    .font(.caption.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, MoltisTokens.Space.md)
                    .foregroundStyle(tint)
                    .background(
                        tint.opacity(MoltisTokens.Opacity.tint),
                        in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                    )
            }
            .buttonStyle(.plain)
        }
    }

    @ViewBuilder
    private var syncBadge: some View {
        if let boundCron {
            Label(boundCron.enabled ? boundCron.name : "Paused", systemImage: "clock.arrow.2.circlepath")
                .font(.caption2.weight(.semibold))
                .foregroundStyle(boundCron.enabled ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.unknown)
                .padding(.horizontal, MoltisTokens.Space.md)
                .padding(.vertical, MoltisTokens.Space.xs)
                .background(
                    (boundCron.enabled ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown)
                        .opacity(MoltisTokens.Opacity.tint),
                    in: Capsule()
                )
        } else if space.autoWorktree {
            Label("Synced", systemImage: "arrow.triangle.2.circlepath")
                .font(.caption2.weight(.semibold))
                .foregroundStyle(tint)
                .padding(.horizontal, MoltisTokens.Space.md)
                .padding(.vertical, MoltisTokens.Space.xs)
                .background(tint.opacity(MoltisTokens.Opacity.tint), in: Capsule())
        }
    }
}
