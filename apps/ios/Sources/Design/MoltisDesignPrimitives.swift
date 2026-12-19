import SwiftUI
import UIKit

// MARK: - Appearance

enum MoltisAppearance: String, CaseIterable, Identifiable {
    case system
    case light
    case dark

    static let storageKey = "moltisAppearance"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .system: "System"
        case .light: "Light"
        case .dark: "Dark"
        }
    }

    var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }
}

// MARK: - Session status

enum MoltisSessionStatus: String, CaseIterable, Equatable, Hashable {
    case blocked
    case working
    case done
    case idle
    case unknown

    var color: Color {
        switch self {
        case .blocked: MoltisTokens.Status.blocked
        case .working: MoltisTokens.Status.working
        case .done: MoltisTokens.Status.done
        case .idle: MoltisTokens.Status.idle
        case .unknown: MoltisTokens.Status.unknown
        }
    }

    var ink: Color {
        switch self {
        case .blocked: MoltisTokens.StatusInk.blocked
        case .working: MoltisTokens.StatusInk.working
        case .done: MoltisTokens.StatusInk.done
        case .idle: MoltisTokens.StatusInk.idle
        case .unknown: MoltisTokens.StatusInk.unknown
        }
    }

    var solid: Color {
        switch self {
        case .blocked: MoltisTokens.StatusSolid.blocked
        case .working: MoltisTokens.StatusSolid.working
        case .done: MoltisTokens.StatusSolid.done
        case .idle: MoltisTokens.StatusSolid.idle
        case .unknown: MoltisTokens.StatusSolid.unknown
        }
    }

    var label: String {
        switch self {
        case .blocked: "Needs you"
        case .working: "Working"
        case .done: "Done"
        case .idle: "Idle"
        case .unknown: "Offline"
        }
    }

    var railSymbol: String? {
        switch self {
        case .blocked: "exclamationmark.circle.fill"
        case .working: "ellipsis.circle.fill"
        case .done: "checkmark.circle.fill"
        case .idle, .unknown: nil
        }
    }

    var badgeSymbol: String? {
        switch self {
        case .blocked: "exclamationmark"
        case .working: "ellipsis"
        case .done: "checkmark"
        case .idle, .unknown: nil
        }
    }

    /// Returns a rail status when a row is unread or actively demanding attention.
    func unreadRail(unread: Bool) -> MoltisSessionStatus? {
        switch self {
        case .blocked, .working:
            return self
        case .done, .idle, .unknown:
            return unread ? .done : nil
        }
    }
}

// MARK: - Button styles & surface actions

enum MoltisButtonKind {
    case prominent
    case secondary
    case quiet
    case destructive
}

extension View {
    @ViewBuilder
    func moltisButtonKind(_ kind: MoltisButtonKind) -> some View {
        if #available(iOS 26, *) {
            switch kind {
            case .prominent:
                self.buttonStyle(.glassProminent)
            case .secondary:
                self.buttonStyle(.glass)
            case .quiet:
                self.buttonStyle(.borderless)
            case .destructive:
                self.buttonStyle(.glassProminent)
                    .tint(MoltisTokens.Status.blocked)
            }
        } else {
            switch kind {
            case .prominent:
                self.buttonStyle(.borderedProminent)
            case .secondary:
                self.buttonStyle(.bordered)
            case .quiet:
                self.buttonStyle(.borderless)
            case .destructive:
                self.buttonStyle(.borderedProminent)
                    .tint(MoltisTokens.Status.blocked)
            }
        }
    }
}

struct MoltisSurfaceAction {
    let label: String
    let perform: () -> Void
}

// MARK: - Settings icon, glyph tile & status pill

struct GlyphTile: View {
    let symbol: String
    let color: Color
    let side: CGFloat

    private static let glyphRatio: CGFloat = 0.62
    private static let cornerRatio: CGFloat = 0.28

    var body: some View {
        Image(systemName: symbol)
            .resizable()
            .scaledToFit()
            .fontWeight(.semibold)
            .foregroundStyle(.white)
            .frame(width: side * Self.glyphRatio, height: side * Self.glyphRatio)
            .frame(width: side, height: side)
            .background(
                color,
                in: RoundedRectangle(cornerRadius: side * Self.cornerRatio, style: .continuous)
            )
            .accessibilityHidden(true)
    }
}

struct SettingsIcon: View {
    let symbol: String
    let color: Color

    var body: some View {
        GlyphTile(symbol: symbol, color: color, side: MoltisTokens.Size.settingsTile)
    }
}

struct StatusPill: View {
    enum Look {
        case tinted
        case filled
        case neutral
    }

    var text: String
    var color: Color = MoltisTokens.Brand.accent
    var ink: Color?
    var solid: Color?
    var look: Look = .tinted
    var symbol: String?
    var trailingSymbol: String?
    var monospacedDigits = false

    var body: some View {
        HStack(spacing: 3) {
            if let symbol {
                Image(systemName: symbol)
                    .font(.system(size: MoltisTokens.Icon.badge, weight: .semibold))
            }
            Text(verbatim: text).lineLimit(1)
            if let trailingSymbol {
                Image(systemName: trailingSymbol)
                    .font(.system(size: MoltisTokens.Icon.badge, weight: .semibold))
            }
        }
        .font(monospacedDigits ? .caption.weight(.semibold).monospacedDigit() : .caption.weight(.semibold))
        .foregroundStyle(foregroundStyle)
        .padding(.horizontal, MoltisTokens.Space.md)
        .padding(.vertical, 3)
        .background(backgroundStyle, in: Capsule())
    }

    private var foregroundStyle: AnyShapeStyle {
        switch look {
        case .tinted: AnyShapeStyle(ink ?? color)
        case .filled: AnyShapeStyle(.white)
        case .neutral: AnyShapeStyle(.secondary)
        }
    }

    private var backgroundStyle: AnyShapeStyle {
        switch look {
        case .tinted: AnyShapeStyle(color.opacity(MoltisTokens.Opacity.tint))
        case .filled: AnyShapeStyle(solid ?? color)
        case .neutral: AnyShapeStyle(.fill.tertiary)
        }
    }
}

// MARK: - Account avatar & live connection status dot

enum GatewayConnectionDotState: Equatable {
    case connected
    case connecting
    case attention

    var color: Color {
        switch self {
        case .connected: MoltisTokens.Status.idle
        case .connecting: MoltisTokens.Status.working
        case .attention: MoltisTokens.Status.blocked
        }
    }

    var label: String {
        switch self {
        case .connected: "Connected"
        case .connecting: "Connecting"
        case .attention: "Needs attention"
        }
    }

    static func from(_ state: ConnectionState) -> GatewayConnectionDotState {
        switch state {
        case .connected:
            return .connected
        case .connecting, .reconnecting:
            return .connecting
        case .disconnected, .error, .revoked:
            return .attention
        }
    }
}

struct AccountAvatarView: View {
    var emoji: String
    var dotState: GatewayConnectionDotState
    var size: CGFloat = MoltisTokens.Size.avatarMedium

    var body: some View {
        ZStack {
            Circle()
                .fill(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint))
            Text(emoji)
                .font(.system(size: size * 0.56))
        }
        .frame(width: size, height: size)
        .overlay(alignment: .bottomTrailing) {
            statusDot
        }
        .accessibilityHidden(true)
    }

    private var statusDot: some View {
        let side = max(size * 0.34, 10)
        return ZStack {
            Circle().fill(dotState.color)
            if dotState == .attention {
                Image(systemName: "exclamationmark")
                    .font(.system(size: side * 0.62, weight: .black))
                    .foregroundStyle(.white)
            }
        }
        .frame(width: side, height: side)
        .padding(1.5)
        .background(Color(uiColor: .systemBackground), in: Circle())
        .offset(x: 2, y: 2)
    }
}

struct AccountAvatarButton: View {
    let emoji: String
    let connectionState: ConnectionState
    let action: () -> Void

    var body: some View {
        let dotState = GatewayConnectionDotState.from(connectionState)
        Button(action: action) {
            AccountAvatarView(emoji: emoji, dotState: dotState, size: MoltisTokens.Size.avatarMedium)
                .frame(width: MoltisTokens.Size.tapTarget, height: MoltisTokens.Size.tapTarget)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Account and Settings")
        .accessibilityValue(dotState.label)
        .accessibilityIdentifier("accountAvatarButton")
    }
}
