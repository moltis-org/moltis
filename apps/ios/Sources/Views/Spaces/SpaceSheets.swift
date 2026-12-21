import SwiftUI

struct SpaceStarterPreset: Identifiable {
    var id: String { title }
    let title: String
    let emoji: String
    let context: SpaceRoutineContext
    let goal: String
    let tasks: String

    static let all: [SpaceStarterPreset] = [
        SpaceStarterPreset(
            title: "Morning Brief",
            emoji: "☀️",
            context: .morning,
            goal: "Summarize calendar, priority tasks, and overnight messages every morning.",
            tasks: "Review today's calendar\nCheck urgent messages\nPick top 3 priorities"
        ),
        SpaceStarterPreset(
            title: "Deep Work",
            emoji: "⚡️",
            context: .work,
            goal: "Track active project milestones, pull requests, and engineering focus blocks.",
            tasks: "Clear review queue\nShip primary milestone"
        ),
        SpaceStarterPreset(
            title: "Trip Planner",
            emoji: "✈️",
            context: .travel,
            goal: "Organize flights, hotel bookings, local spots, and packing checklist.",
            tasks: "Confirm flight check-in\nPack chargers & passport"
        ),
        SpaceStarterPreset(
            title: "Weekend Reset",
            emoji: "🏡",
            context: .weekend,
            goal: "Keep errands, home projects, and reading list calm and organized.",
            tasks: "Groceries & meal prep\nPlan next week"
        )
    ]
}

// MARK: - Create Space by Chatting Sheet

struct CreateSpaceByChattingSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var assistantStore: AssistantStore

    let onCreated: (String?) -> Void

    @State private var title = ""
    @State private var emoji = "✨"
    @State private var goal = ""
    @State private var directory = ""
    @State private var selectedContexts: Set<SpaceRoutineContext> = [.work]
    @State private var starterChecklistText = ""
    @State private var isCreating = false

    var body: some View {
        NavigationStack {
            Form {
                Section("Quick Starters") {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: MoltisTokens.Space.md) {
                            ForEach(SpaceStarterPreset.all) { preset in
                                Button {
                                    applyPreset(preset)
                                } label: {
                                    HStack(spacing: MoltisTokens.Space.sm) {
                                        Text(preset.emoji)
                                        Text(preset.title).font(.caption.weight(.semibold))
                                    }
                                    .padding(.horizontal, MoltisTokens.Space.lg)
                                    .padding(.vertical, MoltisTokens.Space.md)
                                    .background(
                                        MoltisTokens.spaceTint(for: preset.title).opacity(MoltisTokens.Opacity.tint),
                                        in: Capsule()
                                    )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.vertical, MoltisTokens.Space.xs)
                    }
                }

                Section("Space Details") {
                    HStack {
                        TextField("✨", text: $emoji).frame(width: 40).multilineTextAlignment(.center)
                        TextField("Space name (e.g. Launch Prep)", text: $title)
                    }
                    TextField("What should Moltis track or automate here?", text: $goal, axis: .vertical)
                        .lineLimit(2...4)
                    TextField("Optional project directory path", text: $directory)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }

                Section("Routine Contexts") {
                    ForEach(SpaceRoutineContext.assignableCases) { context in
                        Toggle(isOn: binding(for: context)) {
                            Label(context.title, systemImage: context.systemImage)
                        }
                    }
                }

                Section("Starter Checklist (one per line)") {
                    TextEditor(text: $starterChecklistText).frame(minHeight: 80)
                }
            }
            .navigationTitle("Create Space")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button {
                        Task { await createSpace() }
                    } label: {
                        if isCreating { ProgressView() } else { Text("Create & Chat") }
                    }
                    .disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isCreating)
                }
            }
        }
    }

    private func applyPreset(_ preset: SpaceStarterPreset) {
        title = preset.title
        emoji = preset.emoji
        goal = preset.goal
        selectedContexts = [preset.context]
        starterChecklistText = preset.tasks
    }

    private func binding(for context: SpaceRoutineContext) -> Binding<Bool> {
        Binding(
            get: { selectedContexts.contains(context) },
            set: { enabled in
                if enabled { selectedContexts.insert(context) } else { selectedContexts.remove(context) }
            }
        )
    }

    private func createSpace() async {
        isCreating = true
        let items = starterChecklistText
            .components(separatedBy: .newlines)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let result = await assistantStore.createSpaceByChatting(
            title: title,
            emoji: emoji,
            goal: goal,
            routineContexts: Array(selectedContexts),
            directory: directory.isEmpty ? nil : directory,
            starterChecklist: items
        )
        isCreating = false
        dismiss()
        onCreated(result.sessionKey)
    }
}

// MARK: - Customize Space Sheet

struct SpaceCustomizeSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var assistantStore: AssistantStore

    let space: SpaceItem

    @State private var emoji: String
    @State private var subtitle: String
    @State private var selectedContexts: Set<SpaceRoutineContext>
    @State private var boundCronId: String

    private let emojiChoices = ["✨", "☀️", "⚡️", "🏡", "✈️", "📊", "🏃", "📚", "🎯", "🧠"]

    init(space: SpaceItem) {
        self.space = space
        _emoji = State(initialValue: space.emoji)
        _subtitle = State(initialValue: space.subtitle ?? "")
        _selectedContexts = State(initialValue: Set(space.routineContexts))
        _boundCronId = State(initialValue: space.boundCronId ?? "")
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Appearance") {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: MoltisTokens.Space.md) {
                            ForEach(emojiChoices, id: \.self) { choice in
                                Button { emoji = choice } label: {
                                    Text(choice)
                                        .font(.title2)
                                        .frame(width: 42, height: 42)
                                        .background(
                                            emoji == choice
                                                ? MoltisTokens.Brand.accent.opacity(0.22)
                                                : Color(uiColor: .tertiarySystemFill),
                                            in: Circle()
                                        )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.vertical, MoltisTokens.Space.xs)
                    }
                    TextField("Subtitle or focus", text: $subtitle)
                }

                Section("Routine Contexts") {
                    ForEach(SpaceRoutineContext.assignableCases) { context in
                        Toggle(isOn: Binding(
                            get: { selectedContexts.contains(context) },
                            set: { enabled in
                                if enabled {
                                    selectedContexts.insert(context)
                                } else {
                                    selectedContexts.remove(context)
                                }
                            }
                        )) {
                            Label(context.title, systemImage: context.systemImage)
                        }
                    }
                }

                Section("Bound Cron Job") {
                    Picker("Scheduled routine", selection: $boundCronId) {
                        Text("None").tag("")
                        ForEach(assistantStore.cronJobs) { job in
                            Text(job.name).tag(job.id)
                        }
                    }
                }
            }
            .navigationTitle("Customize Space")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        assistantStore.updateSpaceCustomization(
                            spaceId: space.id,
                            emoji: emoji,
                            subtitle: subtitle.isEmpty ? nil : subtitle,
                            routineContexts: Array(selectedContexts),
                            boundCronId: boundCronId.isEmpty ? nil : boundCronId
                        )
                        dismiss()
                    }
                }
            }
        }
    }
}

// MARK: - Add Metric & Update Prompt Sheets

struct AddSpaceMetricSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var assistantStore: AssistantStore

    let spaceId: String

    @State private var label = ""
    @State private var value = ""
    @State private var symbol = "sparkles"

    private let symbols = ["sparkles", "flame.fill", "clock", "checkmark.circle", "dollarsign.circle", "heart.fill"]

    var body: some View {
        NavigationStack {
            Form {
                Section("Metric") {
                    TextField("Label (e.g. Budget, Open PRs)", text: $label)
                    TextField("Value (e.g. $420, 3 active)", text: $value)
                }

                Section("Icon") {
                    HStack(spacing: MoltisTokens.Space.lg) {
                        ForEach(symbols, id: \.self) { iconName in
                            Button { symbol = iconName } label: {
                                Image(systemName: iconName)
                                    .font(.headline)
                                    .foregroundStyle(symbol == iconName ? .white : .primary)
                                    .frame(width: 38, height: 38)
                                    .background(
                                        symbol == iconName
                                            ? MoltisTokens.Brand.accent
                                            : Color(uiColor: .tertiarySystemFill),
                                        in: Circle()
                                    )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .navigationTitle("Add Metric")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add") {
                        let trimmedLabel = label.trimmingCharacters(in: .whitespacesAndNewlines)
                        let trimmedValue = value.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !trimmedLabel.isEmpty, !trimmedValue.isEmpty else { return }
                        assistantStore.upsertSpaceMetric(
                            spaceId: spaceId,
                            metric: SpaceMetric(label: trimmedLabel, value: trimmedValue, symbol: symbol)
                        )
                        dismiss()
                    }
                    .disabled(
                        label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            || value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    )
                }
            }
        }
    }
}

struct UpdateSpacePromptSheet: View {
    @Environment(\.dismiss) private var dismiss
    let space: SpaceItem
    @Binding var promptText: String
    let onSubmit: (String) -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section("Update \(space.emoji) \(space.title)") {
                    TextEditor(text: $promptText).frame(minHeight: 110)
                    Text("Ask Moltis to refresh metrics, triage tasks, or summarize recent progress for this Space.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Update via Prompt")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Send") {
                        let trimmed = promptText.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !trimmed.isEmpty else { return }
                        dismiss()
                        onSubmit("[\(space.title)] \(trimmed)")
                    }
                    .disabled(promptText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .presentationDetents([.medium])
    }
}
