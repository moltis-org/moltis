import SwiftUI

extension ManagedAgent {
    /// Brand tile for membership rows, falling back to a terminal glyph.
    var brandIcon: OnboardingBrandIconSpec {
        switch id {
        case "codex":
            OnboardingBrandIconSpec(assetName: "brand-openai", fallbackSymbol: "terminal.fill", hexColor: 0x10A37F)
        case "claude":
            OnboardingBrandIconSpec(assetName: "brand-anthropic", fallbackSymbol: "terminal.fill", hexColor: 0xD97757)
        case "antigravity":
            OnboardingBrandIconSpec(assetName: "brand-google", fallbackSymbol: "sparkles", hexColor: 0x4285F4)
        case "copilot":
            OnboardingBrandIconSpec(
                assetName: "brand-github-copilot", fallbackSymbol: "terminal.fill", hexColor: 0x24292F
            )
        case "gemini":
            OnboardingBrandIconSpec(assetName: "brand-gemini", fallbackSymbol: "terminal.fill", hexColor: 0x4285F4)
        case "kimi":
            OnboardingBrandIconSpec(assetName: "brand-moonshot", fallbackSymbol: "terminal.fill", hexColor: 0x16191E)
        default:
            PostDeployOnboardingCatalog.iconForACPAgent(kind: id)
        }
    }
}
