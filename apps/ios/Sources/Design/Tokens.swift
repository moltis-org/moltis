import SwiftUI
import UIKit

/// Shared design tokens for the Moltis iOS app, modeled after Sheprd's
/// mobile design system with contrast-safe fill, ink, and solid triplets.
enum MoltisTokens {
    enum Brand {
        static let accent = adaptive(light: 0xD4582F, dark: 0xE06B42)
        static let accentInk = adaptive(light: 0xA63B19, dark: 0xF28C68)
        static let accentSolid = rgb(0xC94B22)
        static let digitalOcean = adaptive(light: 0x0069FF, dark: 0x0080FF)
    }

    enum Status {
        static let blocked = adaptive(light: 0xE5484D, dark: 0xE5484D)
        static let working = adaptive(light: 0xB67400, dark: 0xF5A623)
        static let done = adaptive(light: 0x109384, dark: 0x12A594)
        static let idle = adaptive(light: 0x2B9361, dark: 0x30A46C)
        static let unknown = adaptive(light: 0x79848F, dark: 0x8B949E)
    }

    enum StatusInk {
        static let blocked = adaptive(light: 0xAB181D, dark: 0xEF9194)
        static let working = adaptive(light: 0x7B4E00, dark: 0xF5A623)
        static let done = adaptive(light: 0x0B6359, dark: 0x15BFAB)
        static let idle = adaptive(light: 0x1E6543, dark: 0x38C07F)
        static let unknown = adaptive(light: 0x525A62, dark: 0xA6ADB4)
    }

    enum StatusSolid {
        static let blocked = rgb(0xAB181D)
        static let working = rgb(0x7B4E00)
        static let done = rgb(0x0B6359)
        static let idle = rgb(0x1E6543)
        static let unknown = rgb(0x525A62)
    }

    /// Deterministic tints for Spaces, projects, and tags.
    static let spacePalette: [Color] = [
        adaptive(light: 0x2B9556, dark: 0x2E9E5B),
        adaptive(light: 0xC76916, dark: 0xE67E22),
        adaptive(light: 0x2F7CF6, dark: 0x2F7CF6),
        adaptive(light: 0x8E4EC6, dark: 0x975CCA),
        adaptive(light: 0xD6409F, dark: 0xD6409F),
        adaptive(light: 0x109384, dark: 0x12A594),
        adaptive(light: 0x5B5BD6, dark: 0x6B6BDA),
        adaptive(light: 0x9C6644, dark: 0xA36B47)
    ]

    static func spaceTint(for name: String) -> Color {
        let sum = name.lowercased().unicodeScalars.reduce(0) { $0 + Int($1.value) }
        return spacePalette[sum % spacePalette.count]
    }

    enum Space {
        static let xxs: CGFloat = 2
        static let xs: CGFloat = 4
        static let sm: CGFloat = 6
        static let md: CGFloat = 8
        static let lg: CGFloat = 12
        static let xl: CGFloat = 16
        static let xxl: CGFloat = 20
        static let xxxl: CGFloat = 24
    }

    enum Radius {
        static let xs: CGFloat = 8
        static let sm: CGFloat = 12
        static let md: CGFloat = 16
        static let lg: CGFloat = 22
        static let xl: CGFloat = 28
    }

    enum Size {
        static let avatarSmall: CGFloat = 24
        static let avatarMedium: CGFloat = 32
        static let avatarLarge: CGFloat = 44
        static let settingsTile: CGFloat = 30
        static let statusRail: CGFloat = 3.5
        static let orbitStroke: CGFloat = 1.8
        static let iconCircle: CGFloat = 36
        static let composerButton: CGFloat = 40
        static let tapTarget: CGFloat = 44
    }

    enum Icon {
        static let badge: CGFloat = 11
        static let xs: CGFloat = 13
        static let sm: CGFloat = 16
        static let md: CGFloat = 20
        static let lg: CGFloat = 24
    }

    enum Opacity {
        static let tint: Double = 0.15
        static let tintBorder: Double = 0.35
        static let bannerFill: Double = 0.12
        static let bannerBorder: Double = 0.30
        static let orbitTrack: Double = 0.30
    }

    enum Motion {
        static let press: Double = 0.10
        static let leave: Double = 0.15
        static let push: Double = 0.22
        static let quick: Double = 0.25
        static let arrive: Double = 0.35
        static let orbitPeriod: Double = 0.90
    }

    static func rgb(_ hex: UInt32) -> Color {
        let red = Double((hex >> 16) & 0xFF) / 255.0
        let green = Double((hex >> 8) & 0xFF) / 255.0
        let blue = Double(hex & 0xFF) / 255.0
        return Color(red: red, green: green, blue: blue)
    }

    static func adaptive(light: UInt32, dark: UInt32) -> Color {
        Color(uiColor: UIColor { traits in
            traits.userInterfaceStyle == .dark ? UIColor(rgb(dark)) : UIColor(rgb(light))
        })
    }
}

// MARK: - iOS 26 Liquid Glass compatibility helpers

extension View {
    @ViewBuilder
    func moltisGlassCard(cornerRadius: CGFloat = MoltisTokens.Radius.md) -> some View {
        if #available(iOS 26, *) {
            self.glassEffect(in: .rect(cornerRadius: cornerRadius))
        } else {
            self.background(
                .ultraThinMaterial,
                in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            )
        }
    }

    @ViewBuilder
    func moltisGlassCapsule() -> some View {
        if #available(iOS 26, *) {
            self.glassEffect(in: .capsule)
        } else {
            self.background(.ultraThinMaterial, in: Capsule())
        }
    }

    @ViewBuilder
    func moltisGlassCircle() -> some View {
        if #available(iOS 26, *) {
            self.glassEffect(in: .circle)
        } else {
            self.background(.ultraThinMaterial, in: Circle())
        }
    }
}
