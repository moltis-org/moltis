import SwiftUI

struct RoutineStatusTag: View {
    let text: String
    let fill: Color
    let ink: Color

    var body: some View {
        Text(text)
            .font(.caption2.weight(.semibold))
            .foregroundStyle(ink)
            .padding(.horizontal, MoltisTokens.Space.md)
            .padding(.vertical, 3)
            .background(fill.opacity(MoltisTokens.Opacity.tint), in: Capsule())
    }
}

struct HeartbeatRoutineCard: View {
    let heartbeat: HeartbeatSummary?
    let isRunning: Bool
    let isConnected: Bool
    let onRunNow: () -> Void

    private var isEnabled: Bool {
        heartbeat?.enabled == true
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            HStack(alignment: .center, spacing: MoltisTokens.Space.md) {
                Image(systemName: "waveform.path.ecg")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(isEnabled ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown)
                    .frame(width: 36, height: 36)
                    .background(
                        (isEnabled ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown)
                            .opacity(MoltisTokens.Opacity.tint),
                        in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                    )

                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text("Assistant Heartbeat").font(.headline)
                        RoutineStatusTag(
                            text: isEnabled ? "Active" : "Paused",
                            fill: isEnabled ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown,
                            ink: isEnabled ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.unknown
                        )
                    }
                    Text(heartbeat?.scheduleSummary ?? "Not configured")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Spacer()
            }

            HStack(spacing: MoltisTokens.Space.sm) {
                if let channel = heartbeat?.channel {
                    Label(
                        heartbeat?.deliver == true ? "Delivers · \(channel)" : channel,
                        systemImage: "paperplane.fill"
                    )
                    .font(.caption.weight(.medium))
                    .foregroundStyle(MoltisTokens.Brand.accentInk)
                    .padding(.horizontal, MoltisTokens.Space.md)
                    .padding(.vertical, MoltisTokens.Space.xs)
                    .background(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                }
                if let model = heartbeat?.model {
                    Label(model, systemImage: "cpu")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, MoltisTokens.Space.md)
                        .padding(.vertical, MoltisTokens.Space.xs)
                        .background(Color(uiColor: .tertiarySystemFill), in: Capsule())
                }
            }

            if let prompt = heartbeat?.prompt, !prompt.isEmpty {
                Text(prompt).font(.caption).foregroundStyle(.secondary).lineLimit(2)
            }

            Button(action: onRunNow) {
                HStack(spacing: MoltisTokens.Space.sm) {
                    if isRunning { ProgressView().controlSize(.small) } else { Image(systemName: "play.fill") }
                    Text(isRunning ? "Running Heartbeat…" : "Run Now")
                }
                .font(.subheadline.weight(.semibold))
                .frame(maxWidth: .infinity)
                .padding(.vertical, MoltisTokens.Space.md)
                .foregroundStyle(.white)
                .background(
                    MoltisTokens.Brand.accent,
                    in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                )
            }
            .buttonStyle(.plain)
            .disabled(!isConnected || isRunning)
        }
        .padding(.vertical, MoltisTokens.Space.xs)
    }
}

struct CronJobRow: View {
    let job: CronJobItem
    let isRunning: Bool
    let isToggling: Bool
    let isConnected: Bool
    let onToggle: (Bool) -> Void
    let onRunOnce: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            HStack(alignment: .center) {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(job.name).font(.body.weight(.semibold))
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Text(job.scheduleBadge).font(.caption).foregroundStyle(.secondary)
                        if let updated = job.updatedAt {
                            Text("· Updated \(updated.formatted(date: .abbreviated, time: .shortened))")
                                .font(.caption)
                                .foregroundStyle(.tertiary)
                        }
                    }
                }
                Spacer()
                Toggle("", isOn: Binding(get: { job.enabled }, set: { onToggle($0) }))
                    .labelsHidden()
                    .disabled(!isConnected || isToggling)
            }

            HStack {
                RoutineStatusTag(
                    text: job.enabled ? "Enabled" : "Paused",
                    fill: job.enabled ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown,
                    ink: job.enabled ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.unknown
                )
                Spacer()
                Button(action: onRunOnce) {
                    HStack(spacing: MoltisTokens.Space.xs) {
                        if isRunning { ProgressView().controlSize(.mini) } else { Image(systemName: "play.fill") }
                        Text("Run Once")
                    }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(MoltisTokens.Brand.accentInk)
                    .padding(.horizontal, MoltisTokens.Space.lg)
                    .padding(.vertical, MoltisTokens.Space.sm)
                    .background(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                }
                .buttonStyle(.plain)
                .disabled(!isConnected || isRunning)
            }
        }
        .padding(.vertical, MoltisTokens.Space.xs)
    }
}

struct PendingSenderApprovalCard: View {
    let sender: PendingChannelSender
    let isBusy: Bool
    let onApprove: () -> Void
    let onDeny: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(sender.displayName).font(.headline)
                    HStack(spacing: MoltisTokens.Space.sm) {
                        if let channelType = sender.channelType {
                            Text(channelType.capitalized)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(MoltisTokens.StatusInk.working)
                        }
                        Text("\(sender.messageCount) msg").font(.caption).foregroundStyle(.secondary)
                    }
                }
                Spacer()
                if let code = sender.otpCode {
                    Text("OTP \(code)")
                        .font(.caption.weight(.bold).monospaced())
                        .foregroundStyle(MoltisTokens.StatusInk.working)
                        .padding(.horizontal, MoltisTokens.Space.md)
                        .padding(.vertical, MoltisTokens.Space.xs)
                        .background(MoltisTokens.Status.working.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                }
            }

            HStack(spacing: MoltisTokens.Space.md) {
                Button(action: onApprove) {
                    Label("Approve", systemImage: "checkmark")
                        .font(.subheadline.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, MoltisTokens.Space.md)
                        .foregroundStyle(.white)
                        .background(
                            MoltisTokens.StatusSolid.idle,
                            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                        )
                }
                .buttonStyle(.plain)
                .disabled(isBusy)

                Button(action: onDeny) {
                    Label("Deny", systemImage: "xmark")
                        .font(.subheadline.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, MoltisTokens.Space.md)
                        .foregroundStyle(MoltisTokens.StatusInk.blocked)
                        .background(
                            MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.tint),
                            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                        )
                }
                .buttonStyle(.plain)
                .disabled(isBusy)
            }
        }
        .padding(.vertical, MoltisTokens.Space.xs)
    }
}

struct ChannelStatusChip: View {
    let channel: ChannelSummary

    var body: some View {
        let tint = channel.isOnline ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown
        let ink = channel.isOnline ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.unknown
        return HStack(spacing: MoltisTokens.Space.sm) {
            Image(systemName: channel.systemImage).font(.caption).foregroundStyle(ink)
            Text(channel.name).font(.caption.weight(.semibold)).foregroundStyle(.primary)
            Circle().fill(tint).frame(width: 7, height: 7)
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.md)
        .background(tint.opacity(MoltisTokens.Opacity.tint), in: Capsule())
    }
}

struct McpServerChip: View {
    let server: McpServerSummary

    var body: some View {
        let tint = server.isRunning ? MoltisTokens.Status.done : MoltisTokens.Status.unknown
        let ink = server.isRunning ? MoltisTokens.StatusInk.done : MoltisTokens.StatusInk.unknown
        return HStack(spacing: MoltisTokens.Space.sm) {
            Circle().fill(tint).frame(width: 7, height: 7)
            Text(server.displayName).font(.caption.weight(.semibold)).foregroundStyle(.primary)
            Text("\(server.toolCount)")
                .font(.caption2.weight(.bold).monospacedDigit())
                .foregroundStyle(ink)
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(tint.opacity(0.22), in: Capsule())
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.md)
        .background(tint.opacity(MoltisTokens.Opacity.tint), in: Capsule())
    }
}

struct MemoryIndexRow: View {
    let memory: MemorySummary?

    var body: some View {
        HStack(spacing: MoltisTokens.Space.lg) {
            Image(systemName: "brain.head.profile")
                .font(.title3)
                .foregroundStyle(MoltisTokens.Brand.accent)
                .frame(width: 34, height: 34)
                .background(
                    MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint),
                    in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                )

            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                HStack(spacing: MoltisTokens.Space.sm) {
                    Text("Memory Index").font(.subheadline.weight(.semibold))
                    if let backend = memory?.backend {
                        Text(backend.uppercased())
                            .font(.caption2.weight(.bold))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(Color(uiColor: .tertiarySystemFill), in: Capsule())
                    }
                }
                if let memory, memory.enabled {
                    Text("\(memory.fileCount) files · \(memory.chunkCount) indexed chunks")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    Text("Memory indexing disabled").font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
        }
    }
}

struct InstalledSkillsSheet: View {
    @Environment(\.dismiss) private var dismiss
    let skills: [SkillSummary]

    var body: some View {
        NavigationStack {
            Group {
                if skills.isEmpty {
                    ContentUnavailableView(
                        "No skills installed",
                        systemImage: "puzzlepiece.extension",
                        description: Text("Skills installed on your Moltis gateway will appear here.")
                    )
                } else {
                    List(skills) { skill in
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                            HStack(spacing: MoltisTokens.Space.sm) {
                                Text(skill.name).font(.headline)
                                Spacer()
                                if skill.isProtected {
                                    Image(systemName: "lock.shield.fill")
                                        .font(.caption)
                                        .foregroundStyle(MoltisTokens.Brand.accent)
                                }
                                RoutineStatusTag(
                                    text: skill.eligible ? "Ready" : "Needs Setup",
                                    fill: skill.eligible ? MoltisTokens.Status.idle : MoltisTokens.Status.working,
                                    ink: skill.eligible ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.working
                                )
                            }
                            Text(skill.description).font(.subheadline).foregroundStyle(.secondary)
                        }
                        .padding(.vertical, MoltisTokens.Space.xs)
                    }
                }
            }
            .navigationTitle("Installed Skills")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }
}
