import Foundation

// MARK: - Channel Catalog

enum OnboardingChannelType: String, CaseIterable, Identifiable, Sendable {
    case telegram
    case whatsapp
    case discord
    case slack
    case msteams
    case matrix
    case nostr
    case signal

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .telegram: "Telegram"
        case .whatsapp: "WhatsApp"
        case .discord: "Discord"
        case .slack: "Slack"
        case .msteams: "Microsoft Teams"
        case .matrix: "Matrix"
        case .nostr: "Nostr"
        case .signal: "Signal"
        }
    }

    var subtitle: String {
        switch self {
        case .telegram: "Bot token from @BotFather"
        case .whatsapp: "Link via QR code"
        case .discord: "Bot token from Developer Portal"
        case .slack: "Socket Mode or Events API app"
        case .msteams: "Azure Bot & Teams webhook"
        case .matrix: "Homeserver & encrypted E2E rooms"
        case .nostr: "Encrypted DMs via nsec key"
        case .signal: "Self-hosted signal-cli bridge"
        }
    }

    var icon: OnboardingBrandIconSpec {
        switch self {
        case .telegram:
            OnboardingBrandIconSpec(assetName: "brand-telegram", fallbackSymbol: "paperplane.fill", hexColor: 0x26A5E4)
        case .whatsapp:
            OnboardingBrandIconSpec(
                assetName: "brand-whatsapp",
                fallbackSymbol: "phone.bubble.fill",
                hexColor: 0x25D366
            )
        case .discord:
            OnboardingBrandIconSpec(
                assetName: "brand-discord",
                fallbackSymbol: "bubble.left.and.bubble.right.fill",
                hexColor: 0x5865F2
            )
        case .slack:
            OnboardingBrandIconSpec(assetName: "brand-slack", fallbackSymbol: "number.square.fill", hexColor: 0x4A154B)
        case .msteams:
            OnboardingBrandIconSpec(assetName: "brand-msteams", fallbackSymbol: "person.2.fill", hexColor: 0x6264A7)
        case .matrix:
            OnboardingBrandIconSpec(
                assetName: "brand-matrix",
                fallbackSymbol: "square.grid.2x2.fill",
                hexColor: 0x0DBD8B
            )
        case .nostr:
            OnboardingBrandIconSpec(assetName: "brand-nostr", fallbackSymbol: "bolt.circle.fill", hexColor: 0x8B5CF6)
        case .signal:
            OnboardingBrandIconSpec(assetName: "brand-signal", fallbackSymbol: "lock.bubble.fill", hexColor: 0x3A76F0)
        }
    }

    var portalURL: String? {
        switch self {
        case .telegram: "https://t.me/BotFather"
        case .whatsapp: nil
        case .discord: "https://discord.com/developers/applications"
        case .slack: "https://api.slack.com/apps"
        case .msteams: "https://dev.teams.microsoft.com/apps"
        case .matrix: "https://docs.moltis.org/channels/matrix.html"
        case .nostr: nil
        case .signal: "https://docs.moltis.org/channels/signal.html"
        }
    }

    var portalLabel: String? {
        switch self {
        case .telegram: "Open @BotFather"
        case .whatsapp: nil
        case .discord: "Discord Developer Portal"
        case .slack: "Open api.slack.com/apps"
        case .msteams: "Teams Developer Portal"
        case .matrix: "Matrix Setup Docs"
        case .nostr: nil
        case .signal: "Signal Setup Docs"
        }
    }

    var setupSteps: [String] {
        switch self {
        case .telegram:
            [
                "Open @BotFather in Telegram and send /newbot.",
                "Pick a display name and username ending in 'bot'.",
                "Copy the HTTP API token and paste it below."
            ]
        case .whatsapp:
            [
                "Create a WhatsApp channel link on your Moltis server.",
                "Open WhatsApp > Settings > Linked Devices > Link a Device.",
                "Scan the QR code from your Moltis web UI (only new messages sync)."
            ]
        case .discord:
            [
                "Create an Application in the Discord Developer Portal.",
                "Open Bot tab, reset & copy the Bot Token.",
                "Enable Message Content Intent under Privileged Gateway Intents.",
                "Paste the token below — we'll generate your server invite link."
            ]
        case .slack:
            [
                "Create a new app at api.slack.com/apps.",
                "Add Bot scopes: app_mentions:read, chat:write, files:write, im:history, reactions:write.",
                "Enable Socket Mode and create an App-Level Token (connections:write).",
                "Install to workspace and copy the Bot Token (xoxb-…) and App Token (xapp-…)."
            ]
        case .msteams:
            [
                "Register an Azure Bot / Teams App in the Teams Developer Portal.",
                "Copy the Microsoft App ID and client secret (App Password).",
                "Set the Bot Messaging Endpoint to the HTTPS URL shown below."
            ]
        case .matrix:
            [
                "Create a dedicated Matrix bot user (e.g. @mybot:matrix.org).",
                "Use Password auth to enable E2E encrypted rooms automatically.",
                "Moltis generates the local account ID from your Matrix user."
            ]
        case .nostr:
            [
                "Generate or paste an existing Nostr secret key (nsec1… or 64-char hex).",
                "Keep the default relays or customize your relay list.",
                "Add your npub1… public key to the allowlist to DM your assistant."
            ]
        case .signal:
            [
                "Run signal-cli daemon linked to your bot's phone number.",
                "Enter the phone number (+E.164) and daemon URL below.",
                "Add your own phone number to the DM allowlist."
            ]
        }
    }
}

extension PostDeployOnboardingCatalog {
    /// Computes a Discord OAuth bot invite link from a standard Discord bot token,
    /// matching the web onboarding helper in `channel-forms.tsx`.
    static func discordInviteURL(from token: String) -> String? {
        let trimmed = token.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count >= 3 else { return nil }
        var base64 = String(parts[0])
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = base64.count % 4
        if remainder != 0 {
            base64 += String(repeating: "=", count: 4 - remainder)
        }
        guard let data = Data(base64Encoded: base64),
              let clientID = String(data: data, encoding: .utf8),
              !clientID.isEmpty,
              clientID.allSatisfy(\.isNumber) else {
            return nil
        }
        return "https://discord.com/oauth2/authorize?client_id=\(clientID)&scope=bot&permissions=100352"
    }
}
