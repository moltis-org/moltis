import SwiftUI

struct RoutinesTabView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore

    @State var showSkillsSheet = false

    var body: some View {
        NavigationStack {
            List {
                statusFeedbackSection
                heartbeatSection
                pendingApprovalsSection
                scheduledCronsSection
                channelsAndMcpSection
                memoryAndSkillsSection
            }
            .listStyle(.insetGrouped)
            .navigationTitle("Routines")
            .refreshable {
                await assistantStore.refreshAll()
            }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        Task { await assistantStore.refreshAll() }
                    } label: {
                        if assistantStore.isLoadingRoutines || assistantStore.isLoadingOverview {
                            ProgressView()
                        } else {
                            Image(systemName: "arrow.clockwise")
                        }
                    }
                    .accessibilityLabel("Refresh routines")
                }
            }
            .sheet(isPresented: $showSkillsSheet) {
                InstalledSkillsSheet(skills: assistantStore.skills)
            }
            .task {
                if assistantStore.lastRefreshed == nil {
                    await assistantStore.refreshAll()
                }
            }
        }
    }
}

// MARK: - Routine sections

private extension RoutinesTabView {
    @ViewBuilder
    var statusFeedbackSection: some View {
        let hasBanner = !connectionStore.state.isConnected
            || assistantStore.restrictedCapabilities
            || assistantStore.statusMessage != nil
            || assistantStore.errorMessage != nil
            || assistantStore.lastRefreshed != nil

        if hasBanner {
            Section {
                if !connectionStore.state.isConnected {
                    Label("Offline · Showing saved summary", systemImage: "wifi.slash")
                        .font(.subheadline)
                        .foregroundStyle(MoltisTokens.StatusInk.working)
                } else if assistantStore.restrictedCapabilities {
                    Label(
                        "Scoped relay session · Some gateway automation controls are hidden",
                        systemImage: "lock.shield"
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }

                if let statusMessage = assistantStore.statusMessage {
                    dismissibleBanner(
                        text: statusMessage,
                        symbol: "checkmark.circle.fill",
                        color: MoltisTokens.StatusInk.done
                    ) {
                        assistantStore.statusMessage = nil
                    }
                }

                if let errorMessage = assistantStore.errorMessage {
                    dismissibleBanner(
                        text: errorMessage,
                        symbol: "exclamationmark.triangle.fill",
                        color: MoltisTokens.StatusInk.blocked
                    ) {
                        assistantStore.errorMessage = nil
                    }
                }

                if let refreshed = assistantStore.lastRefreshed {
                    Text("Last checked \(refreshed.formatted(date: .omitted, time: .shortened))")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    func dismissibleBanner(
        text: String,
        symbol: String,
        color: Color,
        onDismiss: @escaping () -> Void
    ) -> some View {
        HStack {
            Label(text, systemImage: symbol)
                .font(.subheadline)
                .foregroundStyle(color)
            Spacer()
            Button(action: onDismiss) {
                Image(systemName: "xmark").font(.caption).foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
        }
    }

    var heartbeatSection: some View {
        Section("Heartbeat") {
            HeartbeatRoutineCard(
                heartbeat: assistantStore.heartbeat,
                isRunning: assistantStore.actionInFlight.contains("heartbeat-run"),
                isConnected: connectionStore.state.isConnected
            ) {
                Task { await assistantStore.runHeartbeat() }
            }
        }
    }

    @ViewBuilder
    var pendingApprovalsSection: some View {
        let awaiting = assistantStore.sendersAwaitingApproval
        if !awaiting.isEmpty {
            Section("Pending Channel Approvals") {
                ForEach(awaiting) { sender in
                    PendingSenderApprovalCard(
                        sender: sender,
                        isBusy: assistantStore.actionInFlight.contains("sender-approve-\(sender.id)")
                            || assistantStore.actionInFlight.contains("sender-deny-\(sender.id)"),
                        onApprove: { Task { await assistantStore.approveSender(sender) } },
                        onDeny: { Task { await assistantStore.denySender(sender) } }
                    )
                }
            }
        }
    }

    var scheduledCronsSection: some View {
        Section("Scheduled Crons") {
            if let status = assistantStore.cronStatus {
                HStack(spacing: MoltisTokens.Space.md) {
                    RoutineStatusTag(
                        text: status.running ? "Scheduler Running" : "Scheduler Stopped",
                        fill: status.running ? MoltisTokens.Status.idle : MoltisTokens.Status.working,
                        ink: status.running ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.working
                    )
                    Spacer()
                    Text("\(status.enabledCount)/\(status.jobCount) enabled")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                if let nextRun = status.nextRunAt {
                    let formatted = nextRun.formatted(date: .abbreviated, time: .shortened)
                    Label("Next firing \(formatted)", systemImage: "clock")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            if assistantStore.cronJobs.isEmpty {
                Label("No scheduled cron jobs yet", systemImage: "calendar.badge.clock")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(assistantStore.cronJobs) { job in
                    CronJobRow(
                        job: job,
                        isRunning: assistantStore.actionInFlight.contains("cron-run-\(job.id)"),
                        isToggling: assistantStore.actionInFlight.contains("cron-toggle-\(job.id)"),
                        isConnected: connectionStore.state.isConnected,
                        onToggle: { enabled in
                            Task { await assistantStore.toggleCron(id: job.id, enabled: enabled) }
                        },
                        onRunOnce: {
                            Task { await assistantStore.runCron(id: job.id) }
                        }
                    )
                }
            }
        }
    }

    var channelsAndMcpSection: some View {
        Section("Channels & MCP Tools") {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                HStack {
                    Text("Channels").font(.subheadline.weight(.semibold))
                    Spacer()
                    Text("\(assistantStore.onlineChannelCount)/\(assistantStore.channels.count) online")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if assistantStore.channels.isEmpty {
                    Text("No messaging channels connected.").font(.caption).foregroundStyle(.secondary)
                } else {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            ForEach(assistantStore.channels) { ChannelStatusChip(channel: $0) }
                        }
                    }
                }
            }
            .padding(.vertical, MoltisTokens.Space.xs)

            VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
                HStack {
                    Text("MCP Tool Servers").font(.subheadline.weight(.semibold))
                    Spacer()
                    Text("\(assistantStore.totalMcpToolCount) tools")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                if assistantStore.mcpServers.isEmpty {
                    Text("No MCP servers configured.").font(.caption).foregroundStyle(.secondary)
                } else {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            ForEach(assistantStore.mcpServers) { McpServerChip(server: $0) }
                        }
                    }
                }
            }
            .padding(.vertical, MoltisTokens.Space.xs)
        }
    }

    var memoryAndSkillsSection: some View {
        Section("Memory & Skills") {
            MemoryIndexRow(memory: assistantStore.memory)

            if let usage = assistantStore.usage {
                HStack {
                    Label("Token Usage", systemImage: "chart.bar.fill").font(.subheadline)
                    Spacer()
                    VStack(alignment: .trailing, spacing: 2) {
                        Text("\(usage.formattedTotalTokens) tokens")
                            .font(.subheadline.weight(.semibold).monospacedDigit())
                        if let cost = usage.formattedCost {
                            Text("\(cost) · \(usage.sessionCount) chats")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }

            Button { showSkillsSheet = true } label: {
                HStack {
                    Label("Installed Skills", systemImage: "puzzlepiece.extension.fill")
                        .foregroundStyle(.primary)
                    Spacer()
                    Text("\(assistantStore.skills.count)")
                        .font(.subheadline.weight(.semibold).monospacedDigit())
                        .foregroundStyle(.secondary)
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
            }
            .buttonStyle(.plain)
        }
    }
}
