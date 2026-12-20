import SwiftUI

/// Step 2: Identity & Timezone — pre-fills the iPhone's system timezone by default
/// (editable via a searchable sheet) alongside user name, assistant name, emoji, and theme.
struct PostDeployIdentityStep: View {
    @ObservedObject var model: PostDeployOnboardingModel
    @State private var showingTimezonePicker = false

    var body: some View {
        List {
            userAndTimezoneSection
            assistantSection
        }
        .listStyle(.insetGrouped)
        .sheet(isPresented: $showingTimezonePicker) {
            OnboardingTimezonePickerSheet(
                selectedTimezone: $model.userTimezone,
                detectedTimezone: model.detectedTimezoneID
            )
        }
    }

    private var userAndTimezoneSection: some View {
        Section {
            TextField("Your Name (e.g. Alex)", text: $model.userName)
                .textContentType(.givenName)
                .accessibilityIdentifier("onboarding-user-name")

            Button {
                showingTimezonePicker = true
            } label: {
                HStack(spacing: MoltisTokens.Space.md) {
                    SettingsIcon(symbol: "globe", color: MoltisTokens.Brand.digitalOcean)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                        HStack(spacing: MoltisTokens.Space.sm) {
                            Text("Timezone")
                                .foregroundStyle(.primary)
                            if model.isUsingPhoneTimezone {
                                StatusPill(text: "From iPhone", color: MoltisTokens.Status.done, look: .tinted)
                            }
                        }
                        Text(model.formattedTimezoneLabel(model.userTimezone))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("onboarding-timezone-button")

            if !model.isUsingPhoneTimezone {
                Button("Reset to iPhone Timezone (\(model.detectedTimezoneID))") {
                    model.userTimezone = model.detectedTimezoneID
                }
                .font(.footnote)
                .foregroundStyle(MoltisTokens.Brand.accent)
            }
        } header: {
            Text("About You")
        } footer: {
            Text("Pre-filled from your iPhone timezone so schedules, reminders, and Morning Brief run on local time.")
        }
    }

    private var assistantSection: some View {
        Section {
            TextField("Assistant Name", text: $model.assistantName)
                .accessibilityIdentifier("onboarding-assistant-name")

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: MoltisTokens.Space.md) {
                    ForEach(PostDeployOnboardingCatalog.emojiPresets, id: \.self) { emoji in
                        emojiButton(emoji)
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xs)
            }

            TextField(
                "Personality / Theme (optional)",
                text: $model.assistantTheme,
                prompt: Text("e.g. direct engineer, wise owl, chill fox")
            )

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: MoltisTokens.Space.sm) {
                    ForEach(PostDeployOnboardingCatalog.themePresets, id: \.self) { preset in
                        Button(preset) {
                            model.assistantTheme = preset
                        }
                        .font(.caption.weight(.medium))
                        .padding(.horizontal, MoltisTokens.Space.md)
                        .padding(.vertical, MoltisTokens.Space.xs)
                        .background(
                            model.assistantTheme == preset
                                ? MoltisTokens.Brand.accent.opacity(0.18)
                                : Color(.secondarySystemFill),
                            in: Capsule()
                        )
                        .foregroundStyle(
                            model.assistantTheme == preset ? MoltisTokens.Brand.accent : .primary
                        )
                        .buttonStyle(.plain)
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xxs)
            }
        } header: {
            Text("Your Assistant")
        }
    }

    private func emojiButton(_ emoji: String) -> some View {
        Button {
            model.assistantEmoji = emoji
        } label: {
            Text(emoji)
                .font(.title2)
                .frame(width: MoltisTokens.Size.tapTarget, height: MoltisTokens.Size.tapTarget)
                .background(
                    model.assistantEmoji == emoji
                        ? MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint)
                        : Color.clear,
                    in: Circle()
                )
                .overlay(
                    Circle().strokeBorder(
                        model.assistantEmoji == emoji ? MoltisTokens.Brand.accent : Color.clear,
                        lineWidth: 1.5
                    )
                )
        }
        .buttonStyle(.plain)
    }
}

private struct OnboardingTimezonePickerSheet: View {
    @Binding var selectedTimezone: String
    let detectedTimezone: String
    @Environment(\.dismiss) private var dismiss
    @State private var searchText = ""

    private var filteredIdentifiers: [String] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        if query.isEmpty {
            return TimeZone.knownTimeZoneIdentifiers
        }
        return TimeZone.knownTimeZoneIdentifiers.filter {
            $0.localizedCaseInsensitiveContains(query)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                if searchText.isEmpty {
                    Section("Detected on This iPhone") {
                        timezoneRow(detectedTimezone)
                    }
                }
                Section("All Timezones") {
                    ForEach(filteredIdentifiers, id: \.self) { identifier in
                        timezoneRow(identifier)
                    }
                }
            }
            .searchable(text: $searchText, prompt: "Search city or region")
            .navigationTitle("Select Timezone")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }

    private func timezoneRow(_ identifier: String) -> some View {
        Button {
            selectedTimezone = identifier
            dismiss()
        } label: {
            HStack {
                Text(identifier.replacingOccurrences(of: "_", with: " "))
                    .foregroundStyle(.primary)
                Spacer(minLength: 0)
                if selectedTimezone == identifier {
                    Image(systemName: "checkmark")
                        .foregroundStyle(MoltisTokens.Brand.accent)
                }
            }
        }
    }
}
