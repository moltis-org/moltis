import SwiftUI
import UIKit

/// Renders a crisp vector brand icon from `Assets.xcassets/BrandIcons` inside
/// a brand-tinted rounded tile, falling back cleanly to an SF Symbol.
struct OnboardingBrandIcon: View {
    let spec: OnboardingBrandIconSpec
    var size: CGFloat = 34

    @Environment(\.colorScheme) private var colorScheme

    private var glyphSize: CGFloat { size * 0.56 }
    private var cornerRadius: CGFloat { size * 0.27 }

    /// Lightens near-black and very dark brand tints in Dark Mode so monochrome
    /// marks (GitHub, ElevenLabs, xAI, OpenCode) and deep hues (Slack) keep crisp contrast.
    private var resolvedColor: Color {
        guard colorScheme == .dark else { return spec.color }
        let red = Double((spec.hexColor >> 16) & 0xFF) / 255.0
        let green = Double((spec.hexColor >> 8) & 0xFF) / 255.0
        let blue = Double(spec.hexColor & 0xFF) / 255.0
        let luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue
        guard luminance < 0.22 else { return spec.color }

        let chroma = max(red, green, blue) - min(red, green, blue)
        if chroma < 0.15 {
            return .white
        }
        let lift = 0.52
        return Color(
            red: red + (1.0 - red) * lift,
            green: green + (1.0 - green) * lift,
            blue: blue + (1.0 - blue) * lift
        )
    }

    var body: some View {
        let tint = resolvedColor
        ZStack {
            RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                .fill(tint.opacity(colorScheme == .dark ? 0.18 : 0.14))
                .overlay(
                    RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                        .strokeBorder(tint.opacity(colorScheme == .dark ? 0.30 : 0.26), lineWidth: 0.75)
                )

            if let assetName = spec.assetName, UIImage(named: assetName) != nil {
                Image(assetName)
                    .renderingMode(.template)
                    .resizable()
                    .scaledToFit()
                    .frame(width: glyphSize, height: glyphSize)
                    .foregroundStyle(tint)
            } else {
                Image(systemName: spec.fallbackSymbol)
                    .font(.system(size: glyphSize * 0.88, weight: .semibold))
                    .foregroundStyle(tint)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
