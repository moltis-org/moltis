import SwiftUI

/// Inline setup guide + credential fields for one messaging channel in Step 5.
struct OnboardingChannelInlineForm: View {
    @ObservedObject var model: PostDeployOnboardingModel
    let channel: OnboardingChannelType
    let onConnected: () -> Void

    @State private var accountID: String
    @State private var primaryToken = ""
    @State private var secondaryToken = ""
    @State private var endpointURL: String
    @State private var allowlist = ""
    @State private var dmPolicy = "allowlist"
    @State private var slackMode = "socket_mode"
    @State private var matrixAuthMode = "password"
    @State private var relays = "wss://relay.damus.io, wss://relay.nostr.band, wss://nos.lol"
    @State private var showAdvancedJSON = false
    @State private var advancedJSON = ""

    init(
        model: PostDeployOnboardingModel,
        channel: OnboardingChannelType,
        onConnected: @escaping () -> Void
    ) {
        self.model = model
        self.channel = channel
        self.onConnected = onConnected
        _accountID = State(initialValue: channel == .whatsapp ? "main" : "")
        let initialEndpoint: String = switch channel {
        case .matrix: "https://matrix.org"
        case .signal: "http://127.0.0.1:8080"
        default: ""
        }
        _endpointURL = State(initialValue: initialEndpoint)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            setupGuideCard
            fieldsSection
            advancedJSONDisclosure
            connectButton
        }
    }

    private var setupGuideCard: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            Text("How to get your \(channel.displayName) credentials")
                .font(.footnote.weight(.semibold))
                .foregroundStyle(.primary)

            ForEach(Array(channel.setupSteps.enumerated()), id: \.offset) { idx, line in
                Text("\(idx + 1). \(line)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let portalURL = channel.portalURL,
               let url = URL(string: portalURL),
               let label = channel.portalLabel {
                Link(destination: url) {
                    Label(label, systemImage: "arrow.up.right.square")
                        .font(.caption.weight(.semibold))
                }
                .padding(.top, MoltisTokens.Space.xxs)
            }
        }
        .padding(MoltisTokens.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder
    private var fieldsSection: some View {
        switch channel {
        case .telegram: telegramFields
        case .discord: discordFields
        case .slack: slackFields
        case .whatsapp: whatsappFields
        case .msteams: teamsFields
        case .matrix: matrixFields
        case .nostr: nostrFields
        case .signal: signalFields
        }
    }

    private var telegramFields: some View {
        Group {
            TextField("Bot Username (e.g. my_assistant_bot)", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            SecureField("Bot Token (123456:ABC-DEF…)", text: $primaryToken)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            dmPolicyPicker
            TextField("Allowed Telegram Usernames (comma-separated)", text: $allowlist)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
    }

    private var discordFields: some View {
        Group {
            TextField("Account ID (e.g. my_discord_bot)", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            SecureField("Bot Token from Developer Portal", text: $primaryToken)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            if let invite = PostDeployOnboardingCatalog.discordInviteURL(from: primaryToken),
               let url = URL(string: invite) {
                Link(destination: url) {
                    Label("Invite Bot to Your Discord Server", systemImage: "person.badge.plus")
                        .font(.footnote.weight(.medium))
                }
            }
            dmPolicyPicker
            TextField("Allowed Discord Usernames (comma-separated)", text: $allowlist)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
    }

    private var slackFields: some View {
        Group {
            TextField("Account ID (e.g. my-slack-bot)", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            SecureField("Bot Token (xoxb-…)", text: $primaryToken)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            Picker("Connection Mode", selection: $slackMode) {
                Text("Socket Mode (recommended)").tag("socket_mode")
                Text("Events API (HTTP webhook)").tag("events_api")
            }
            SecureField(
                slackMode == "socket_mode" ? "App-Level Token (xapp-…)" : "Signing Secret",
                text: $secondaryToken
            )
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            dmPolicyPicker
            TextField("Allowed Slack Users (comma-separated)", text: $allowlist)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
    }

    private var whatsappFields: some View {
        Group {
            TextField("Account ID (default: main)", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            dmPolicyPicker
            Button {
                Task { await model.openWebChannelsPage() }
            } label: {
                Label("Open Web UI to Scan WhatsApp QR", systemImage: "qrcode")
                    .frame(maxWidth: .infinity)
            }
            .moltisButtonKind(.secondary)
        }
    }

    private var dmPolicyPicker: some View {
        Picker("DM Policy", selection: $dmPolicy) {
            Text("Allowlist only (recommended)").tag("allowlist")
            Text("Open (anyone)").tag("open")
            Text("Disabled").tag("disabled")
        }
    }

    private var advancedJSONDisclosure: some View {
        DisclosureGroup("Advanced Config JSON (Optional)", isExpanded: $showAdvancedJSON) {
            TextField("{\"reply_to_message\": true}", text: $advancedJSON, axis: .vertical)
                .font(.caption.monospaced())
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .lineLimit(3...6)
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }

    private var connectButton: some View {
        Button {
            Task {
                let (resolvedAccount, config) = buildChannelPayload()
                let ok = await model.addChannel(
                    type: channel,
                    accountID: resolvedAccount,
                    config: config,
                    advancedJSON: advancedJSON
                )
                if ok { onConnected() }
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                if model.isBusy { ProgressView() }
                Text(model.isBusy ? "Connecting…" : "Connect \(channel.displayName)")
            }
            .frame(maxWidth: .infinity)
        }
        .moltisButtonKind(.prominent)
        .tint(MoltisTokens.Brand.accent)
        .disabled(model.isBusy)
    }
}

private extension OnboardingChannelInlineForm {
    var teamsFields: some View {
        let trimmed = accountID.trimmingCharacters(in: .whitespacesAndNewlines)
        let suffix = trimmed.isEmpty ? "<app-id>" : trimmed
        return Group {
            TextField("Microsoft App ID", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            SecureField("App Password (Client Secret)", text: $primaryToken)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            HStack {
                SecureField("Webhook Secret", text: $secondaryToken)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                Button("Generate") {
                    secondaryToken = PostDeployOnboardingModel.randomWebhookSecretHex()
                }
                .font(.caption.weight(.semibold))
            }
            Text("Endpoint: \(model.server.baseURL.absoluteString)/api/channels/msteams/\(suffix)/messages")
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
        }
    }

    var matrixFields: some View {
        Group {
            TextField("Homeserver URL", text: $endpointURL, prompt: Text("https://matrix.org"))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)
            Picker("Authentication", selection: $matrixAuthMode) {
                Text("Password (E2E encrypted)").tag("password")
                Text("Access Token (unencrypted)").tag("access_token")
            }
            TextField("Matrix User ID (@bot:matrix.org)", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            SecureField(matrixAuthMode == "password" ? "Bot Password" : "Access Token", text: $primaryToken)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            dmPolicyPicker
        }
    }

    var nostrFields: some View {
        Group {
            TextField("Account ID (e.g. my-nostr-bot)", text: $accountID)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            SecureField("Secret Key (nsec1… or hex)", text: $primaryToken)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            TextField("Relays (comma-separated)", text: $relays)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            TextField("Allowed npub / hex pubkeys (comma-separated)", text: $allowlist)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
    }

    var signalFields: some View {
        Group {
            TextField("Bot Phone Number (+15551234567)", text: $accountID)
                .keyboardType(.phonePad)
            TextField("signal-cli Daemon URL", text: $endpointURL, prompt: Text("http://127.0.0.1:8080"))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)
            dmPolicyPicker
            TextField("Allowed Phone Numbers (comma-separated)", text: $allowlist)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
    }
    func splitCommaList(_ raw: String) -> [String] {
        raw.split(whereSeparator: { $0 == "," || $0 == "\n" })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    func buildChannelPayload() -> (String, [String: Any]) {
        let entries = splitCommaList(allowlist)
        let token = primaryToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let secondary = secondaryToken.trimmingCharacters(in: .whitespacesAndNewlines)
        switch channel {
        case .telegram, .discord:
            return (accountID, [
                "token": token,
                "dm_policy": dmPolicy,
                "mention_mode": "mention",
                "allowlist": entries
            ])
        case .slack:
            return (accountID, buildSlackConfig(token: token, secondary: secondary, allowlist: entries))
        case .whatsapp:
            let resolved = accountID.trimmingCharacters(in: .whitespacesAndNewlines)
            return (resolved.isEmpty ? "main" : resolved, ["dm_policy": dmPolicy, "allowlist": entries])
        case .msteams:
            let appID = accountID.trimmingCharacters(in: .whitespacesAndNewlines)
            return (appID, ["app_id": appID, "app_password": token, "webhook_secret": secondary])
        case .matrix:
            return buildMatrixPayload(credential: token)
        case .nostr:
            return (accountID, [
                "secret_key": token,
                "relays": splitCommaList(relays),
                "dm_policy": dmPolicy,
                "allowed_pubkeys": entries
            ])
        case .signal:
            return (accountID, [
                "phone_number": accountID.trimmingCharacters(in: .whitespacesAndNewlines),
                "service_url": endpointURL.trimmingCharacters(in: .whitespacesAndNewlines),
                "dm_policy": dmPolicy,
                "allowlist": entries
            ])
        }
    }

    func buildSlackConfig(token: String, secondary: String, allowlist: [String]) -> [String: Any] {
        var config: [String: Any] = [
            "bot_token": token,
            "connection_mode": slackMode,
            "dm_policy": dmPolicy,
            "mention_mode": "mention",
            "allowlist": allowlist,
            "stream_mode": "edit_in_place"
        ]
        if slackMode == "socket_mode" {
            config["app_token"] = secondary
        } else {
            config["signing_secret"] = secondary
        }
        return config
    }

    func buildMatrixPayload(credential: String) -> (String, [String: Any]) {
        let trimmedUser = accountID.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedHost = endpointURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let homeserver = trimmedHost.isEmpty ? "https://matrix.org" : trimmedHost
        let derivedID = trimmedUser
            .replacingOccurrences(of: "@", with: "")
            .replacingOccurrences(of: ":", with: "-")
        var config: [String: Any] = [
            "homeserver": homeserver,
            "ownership_mode": matrixAuthMode == "password" ? "moltis_owned" : "user_managed",
            "dm_policy": dmPolicy,
            "room_policy": "allowlist",
            "mention_mode": "mention",
            "auto_join": "always",
            "otp_self_approval": true
        ]
        if !trimmedUser.isEmpty { config["user_id"] = trimmedUser }
        config[matrixAuthMode == "password" ? "password" : "access_token"] = credential
        return (derivedID, config)
    }
}
