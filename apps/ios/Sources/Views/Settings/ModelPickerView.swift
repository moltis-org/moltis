import SwiftUI

struct ModelPickerLabel: View {
    @EnvironmentObject private var modelStore: ModelStore
    let server: String?
    let editable: Bool

    private var selection: (model: String, provider: String) {
        guard let id = modelStore.selectedModelId else {
            return editable ? ("Choose model", "Provider and model") : ("Default", "Host model")
        }
        if let selected = modelStore.models.first(where: { $0.id == id }) {
            return (selected.name, selected.provider)
        }
        let parts = id.components(separatedBy: "::")
        guard parts.count >= 2 else { return (id, "Current model") }
        return (parts.dropFirst().joined(separator: "::"), parts[0])
    }

    var body: some View {
        let selected = selection
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(selected.model)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)
                Text([server, selected.provider].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .lineLimit(1)
            Spacer(minLength: 8)
            if editable {
                Image(systemName: "chevron.down")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity)
        .background(.ultraThinMaterial)
        .clipShape(Capsule())
    }
}

struct ModelPickerView: View {
    @EnvironmentObject var modelStore: ModelStore
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        List {
            if modelStore.isLoading {
                ProgressView("Loading models...")
            }

            ForEach(modelStore.modelsByProvider, id: \.provider) { group in
                Section(group.provider) {
                    ForEach(group.models) { model in
                        Button {
                            Task {
                                await modelStore.selectModel(id: model.id)
                                dismiss()
                            }
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(model.name)
                                        .font(.body)
                                        .foregroundStyle(.primary)
                                    if let tier = model.tier {
                                        Text(tier)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                    }
                                }

                                Spacer()

                                if model.id == modelStore.selectedModelId {
                                    Image(systemName: "checkmark")
                                        .foregroundStyle(.blue)
                                }
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle("Models")
        .refreshable {
            await modelStore.loadModels()
        }
    }
}
