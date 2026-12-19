import SwiftUI
import UIKit

// MARK: - Working orbit

/// A faint ring with a quarter-turn arc orbiting on a shared clock.
/// Holds still under Reduce Motion.
struct WorkingOrbit: View {
    var color: Color = MoltisTokens.Status.working
    var lineWidth: CGFloat = MoltisTokens.Size.orbitStroke
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let period = MoltisTokens.Motion.orbitPeriod

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: reduceMotion)) { context in
            let turn = reduceMotion
                ? 0
                : context.date.timeIntervalSinceReferenceDate
                    .truncatingRemainder(dividingBy: Self.period) / Self.period
            ZStack {
                Circle()
                    .stroke(color.opacity(MoltisTokens.Opacity.orbitTrack), lineWidth: lineWidth)
                Circle()
                    .trim(from: 0, to: 0.25)
                    .stroke(color, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                    .rotationEffect(.degrees(-90 + 360 * turn))
            }
        }
        .accessibilityLabel("Working")
    }
}

// MARK: - Status rail

/// Slim leading status rail on a session row: red when blocked/needs you,
/// amber while working, teal when unread/done. Uses an SF Symbol under
/// Differentiate Without Color so status never relies on color alone.
struct StatusRail: View {
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor
    var status: MoltisSessionStatus
    var dashed = false
    var glyph: Bool?

    static let dashedSymbol = "smallcircle.filled.circle"
    static let dashLength: CGFloat = 5

    private var label: String {
        dashed ? "Still running" : status.label
    }

    var body: some View {
        if let symbol = dashed ? Self.dashedSymbol : status.railSymbol {
            if glyph ?? differentiateWithoutColor {
                Image(systemName: symbol)
                    .font(.system(size: MoltisTokens.Icon.xs, weight: .semibold))
                    .foregroundStyle(status.color)
                    .frame(width: MoltisTokens.Icon.xs, height: MoltisTokens.Icon.xs)
                    .accessibilityLabel(label)
            } else if dashed {
                RailLine()
                    .stroke(
                        status.color,
                        style: StrokeStyle(
                            lineWidth: MoltisTokens.Size.statusRail,
                            dash: [Self.dashLength, Self.dashLength]
                        )
                    )
                    .frame(width: MoltisTokens.Size.statusRail)
                    .clipShape(Capsule())
                    .accessibilityElement()
                    .accessibilityLabel(label)
            } else {
                Capsule()
                    .fill(status.color)
                    .frame(width: MoltisTokens.Size.statusRail)
                    .accessibilityLabel(label)
            }
        }
    }
}

private struct RailLine: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.midX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.midX, y: rect.maxY))
        }
    }
}

private struct LeadingStatusRailModifier: ViewModifier {
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor
    var status: MoltisSessionStatus?
    var dashed: Bool

    func body(content: Content) -> some View {
        content.overlay(alignment: differentiateWithoutColor ? .topLeading : .leading) {
            if let status {
                StatusRail(status: status, dashed: dashed)
                    .padding(.vertical, differentiateWithoutColor ? 4 : 2)
                    .offset(x: differentiateWithoutColor ? -16 : -11)
            }
        }
    }
}

extension View {
    func leadingStatusRail(
        status: MoltisSessionStatus,
        unread: Bool,
        dashed: Bool = false
    ) -> some View {
        modifier(LeadingStatusRailModifier(status: status.unreadRail(unread: unread), dashed: dashed))
    }
}

// MARK: - Banner card

struct BannerCard: View {
    let symbol: String
    var tint: Color = MoltisTokens.Brand.accent
    let title: String
    let message: String
    var primary: MoltisSurfaceAction?
    var secondary: MoltisSurfaceAction?
    var dismiss: (() -> Void)?

    @ScaledMetric(relativeTo: .body) private var tileSide = MoltisTokens.Size.avatarLarge

    var body: some View {
        VStack(alignment: .trailing, spacing: MoltisTokens.Space.lg) {
            HStack(alignment: .top, spacing: MoltisTokens.Space.lg) {
                GlyphTile(symbol: symbol, color: tint, side: tileSide)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(title).font(.headline).foregroundStyle(.primary)
                    if !message.isEmpty {
                        Text(message)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let dismiss {
                    Button(action: dismiss) {
                        Image(systemName: "xmark")
                            .font(.system(size: MoltisTokens.Icon.xs, weight: .bold))
                            .foregroundStyle(.secondary)
                            .frame(width: MoltisTokens.Size.tapTarget, height: MoltisTokens.Size.tapTarget)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .padding(-MoltisTokens.Space.lg)
                    .accessibilityLabel("Dismiss")
                }
            }
            if primary != nil || secondary != nil {
                HStack(spacing: MoltisTokens.Space.md) {
                    if let secondary {
                        Button(secondary.label, action: secondary.perform).moltisButtonKind(.secondary)
                    }
                    if let primary {
                        Button(primary.label, action: primary.perform)
                            .moltisButtonKind(.prominent)
                            .tint(tint)
                    }
                }
            }
        }
        .padding(MoltisTokens.Space.xl)
        .background(
            tint.opacity(MoltisTokens.Opacity.bannerFill),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                .strokeBorder(tint.opacity(MoltisTokens.Opacity.bannerBorder))
        )
        .accessibilityElement(children: .contain)
    }
}

// MARK: - Quick tile button

struct QuickTileButton: View {
    let title: String
    let value: String
    let symbol: String
    var isOn: Bool?
    var busy = false
    var tint: Color = MoltisTokens.Brand.accent
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: MoltisTokens.Space.lg) {
                ZStack {
                    if busy { ProgressView() } else { Image(systemName: symbol).font(.body.weight(.semibold)) }
                }
                .frame(width: 24)
                .foregroundStyle(isOn == true ? tint : .primary)

                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(.primary).lineLimit(1)
                    Text(value).font(.caption).foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.lg)
            .frame(maxWidth: .infinity, minHeight: 58, alignment: .leading)
            .background(
                isOn == true
                    ? AnyShapeStyle(tint.opacity(MoltisTokens.Opacity.tint))
                    : AnyShapeStyle(Color(uiColor: .secondarySystemGroupedBackground)),
                in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue(value)
        .accessibilityAddTraits(isOn == nil ? .isButton : [.isButton, .isToggle])
    }
}

// MARK: - Toast capsule

struct MoltisToastCapsule<Detail: View>: View {
    enum Lead {
        case progress
        case symbol(String, Color)
    }

    let lead: Lead?
    let title: String
    var compact = false
    var progress: Double?
    var action: MoltisSurfaceAction?
    var tap: (() -> Void)?
    var close: (() -> Void)?
    let detail: Detail

    @ScaledMetric(relativeTo: .subheadline) private var wellSize = MoltisTokens.Size.avatarMedium
    @ScaledMetric(relativeTo: .subheadline) private var glyphSize = MoltisTokens.Icon.sm

    init(
        lead: Lead?, title: String, compact: Bool = false, progress: Double? = nil,
        action: MoltisSurfaceAction? = nil, tap: (() -> Void)? = nil, close: (() -> Void)? = nil,
        @ViewBuilder detail: () -> Detail
    ) {
        self.lead = lead
        self.title = title
        self.compact = compact
        self.progress = progress
        self.action = action
        self.tap = tap
        self.close = close
        self.detail = detail()
    }

    var body: some View {
        HStack(spacing: compact ? MoltisTokens.Space.md : MoltisTokens.Space.lg) {
            leadView
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                Text(title).font(.subheadline.weight(.medium)).lineLimit(1).truncationMode(.middle)
                detail.font(.caption).foregroundStyle(.secondary).lineLimit(compact ? 1 : 2)
                if let progress {
                    ProgressView(value: min(max(progress, 0), 1))
                        .progressViewStyle(.linear)
                        .padding(.top, MoltisTokens.Space.xxs)
                }
            }
            if let action {
                if !compact { Spacer(minLength: MoltisTokens.Space.md) }
                Button(action.label, action: action.perform).moltisButtonKind(.secondary).controlSize(.small)
            }
        }
        .padding(.leading, lead == nil ? MoltisTokens.Space.xl : MoltisTokens.Space.md)
        .padding(.trailing, action != nil ? MoltisTokens.Space.md : MoltisTokens.Space.xl)
        .padding(.vertical, MoltisTokens.Space.sm)
        .frame(maxWidth: compact ? nil : .infinity, minHeight: MoltisTokens.Size.tapTarget, alignment: .leading)
        .moltisGlassCapsule()
        .contentShape(Capsule())
        .onTapGesture { tap?() }
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: "Close") { (close ?? tap)?() }
    }

    @ViewBuilder
    private var leadView: some View {
        switch lead {
        case .progress:
            ZStack {
                Circle().fill(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint))
                ProgressView().controlSize(.small)
            }
            .frame(width: wellSize, height: wellSize)
        case .symbol(let name, let color):
            ZStack {
                Circle().fill(color.opacity(MoltisTokens.Opacity.tint))
                Image(systemName: name).font(.system(size: glyphSize, weight: .semibold)).foregroundStyle(color)
            }
            .frame(width: wellSize, height: wellSize)
        case nil:
            EmptyView()
        }
    }
}

extension MoltisToastCapsule where Detail == EmptyView {
    init(
        lead: Lead?, title: String, compact: Bool = false, progress: Double? = nil,
        action: MoltisSurfaceAction? = nil, tap: (() -> Void)? = nil, close: (() -> Void)? = nil
    ) {
        self.init(
            lead: lead, title: title, compact: compact, progress: progress,
            action: action, tap: tap, close: close
        ) { EmptyView() }
    }
}

// MARK: - Empty state view

struct EmptyStateView: View {
    let symbol: String
    let title: String
    let message: String
    var primary: MoltisSurfaceAction?
    var secondary: MoltisSurfaceAction?

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: symbol)
        } description: {
            Text(message)
        } actions: {
            if let primary {
                Button(primary.label, action: primary.perform).moltisButtonKind(.prominent)
            }
            if let secondary {
                Button(secondary.label, action: secondary.perform).moltisButtonKind(.quiet)
            }
        }
    }
}
