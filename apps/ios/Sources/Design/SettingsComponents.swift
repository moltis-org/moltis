import SwiftUI

/// Use as the label of a NavigationLink, or inside SettingsActionRow for router-driven sheets.
struct SettingsRowLabel: View {
    let title: String
    var detail: String?
    let symbol: String
    let color: Color
    var subtitle: String?

    var body: some View {
        HStack(spacing: MoltisTokens.Space.lg) {
            SettingsIcon(symbol: symbol, color: color)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: MoltisTokens.Space.md) {
                    caption.fixedSize(horizontal: true, vertical: false)
                    Spacer(minLength: 0)
                    value.fixedSize(horizontal: true, vertical: false)
                }
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                    caption
                    value
                }
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var caption: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
            Text(title).foregroundStyle(.primary)
            if let subtitle {
                Text(subtitle).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder private var value: some View {
        if let detail {
            Text(detail).font(.subheadline).foregroundStyle(.secondary)
        }
    }
}

struct SettingsActionRow: View {
    let title: String
    var detail: String?
    let symbol: String
    let color: Color
    var subtitle: String?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: MoltisTokens.Space.md) {
                SettingsRowLabel(
                    title: title, detail: detail, symbol: symbol, color: color, subtitle: subtitle
                )
                Image(systemName: "chevron.forward")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tertiary)
                    .accessibilityHidden(true)
            }
            .contentShape(Rectangle())
        }
        .tint(.primary)
    }
}

/// A read-only summary. Wrap in a link or button to open the original setting.
struct SettingsPinLabel: View {
    let title: String
    let value: String
    let symbol: String
    let tint: Color

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            Label(title, systemImage: symbol)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(tint)
            Text(value)
                .font(.headline)
                .foregroundStyle(.primary)
                .monospacedDigit()
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(MoltisTokens.Space.lg)
        .frame(maxWidth: .infinity, minHeight: MoltisTokens.Size.tapTarget, alignment: .leading)
        .background(
            Color(uiColor: .secondarySystemGroupedBackground),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
        )
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue(value)
    }
}
