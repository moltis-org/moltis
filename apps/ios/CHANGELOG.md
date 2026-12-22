# Changelog

All notable changes to the Moltis iOS app will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Fixed

- Cancel pending passkey registration when leaving setup so the sign-in sheet stays closed.

- Save Identity & Timezone independently of the setup WebSocket and show recovery steps if setup is interrupted.

- Keep setup buttons compact above the keyboard and prevent the progress spinner from resizing them while saving.

- Add a passkey during setup on new DigitalOcean servers without copying the generated password or starting web onboarding.

- Open Security & Passkey automatically after DigitalOcean pairing succeeds, including when you resume an interrupted deployment.

- Allow up to five minutes for the DigitalOcean gateway to start before reporting a slow cold install, and keep waiting on the server so Resume Pairing works once the gateway is up.

- Harden DigitalOcean cloud-init deployments: persistently block the cloud metadata endpoint (`169.254.169.254`) and unsolicited external ingress to Docker-published ports via `DOCKER-USER`, configure `host.docker.internal` for sibling headless browser containers, pass `MOLTIS_EXTERNAL_URL` for public HTTPS passkey origins, provision a 2 GB swapfile, and eliminate a brief `"Server Not Ready"` flash when dismissing post-deploy assistant onboarding.

- Hide the idle `"Looking for Moltis nearby…"` scanning pill on the Connect screen while Bonjour runs in the background; only show the pill when a local gateway is discovered or Local Network access is off.

- Keep prompt text and tool arguments off the Lock Screen and Dynamic Island. Reject ambiguous relay addresses and malformed invitation expiry times.

- Stop automatic and manual retries after a confirmed device revocation. Keep retry available after a network drop.

### Added

- From Home, administrators can import conversations from Codex, Claude Code, Hermes, OpenClaw and other AI exports on the connected server. Review individual chats or import all history or the last 30 days. You can edit and approve suggested memories from your own messages after import.
- Model Providers puts memberships first: sign in with your ChatGPT, Claude, Antigravity or GitHub Copilot plan from the phone (the matching coding agent is installed on the gateway first when needed). ChatGPT and Copilot can also be used directly as model providers for Moltis's own assistant (browser sign-in with redirect paste, or device code). Add, rotate or remove any API key the gateway supports.
- New Coding Agents screen (Settings → Assistant & Models, and search), grouped into Memberships and Other Agents, to install ACP coding agents such as Codex, Claude Code and Antigravity on the gateway and sign in with your ChatGPT, Claude, Antigravity or Copilot plan, with live install and sign-in progress.
- The model picker lists installed coding agents. Pick one to run the current chat on it; the chat header shows the bound agent.
- 6-step native iOS post-deploy onboarding wizard with a compact circular progress ring (`1/6`–`6/6`) header: Security & Passkey (clearly highlighting the generated random server password + Face ID passkey in the app and optional password update), Identity & iPhone-detected Timezone, Language Models (proper vector brand icons, Memberships including GitHub Copilot / Copilot Enterprise / OpenAI Codex / Kimi Code, expandable More Providers covering all 14+ cloud providers + Custom URL, and ACP coding agents), Voice (TTS & STT with all Moltis cloud and self-hosted providers), Channels (all 8 channels with authentic icons and inline bot-token setup guides), and Ready summary with Morning Brief routine.
- Searchable 6-category Gateway Settings (`Assistant & Models`, `Channels & Voice`, `Tools & Integrations`, `Automation`, `Security & Access`, `System & Data`) with pinned shortcuts, interactive controls in both connected and Demo Mode, and a dedicated offline-safe `App Preferences` screen under `This iPhone`.
- Redesigned iOS 26 navigation shell with `Home`, `Spaces`, `Routines`, and detached `Search` tabs, floating Liquid Glass `AskAccessoryBar`, half-height `AccountSheet` with Quick Tiles and usage summary, iPad `NavigationSplitView`, and Face ID / Touch ID App Lock.
- Attention-first `Home` inbox with Morning Brief recap banner, inline command approval and channel OTP resolution, unread `StatusRail`, and animated `WorkingOrbit`.
- Rich chat experience with pure-SwiftUI Markdown and copyable fenced code blocks, collapsible Thinking & Tool call timeline, expandable `TurnCompletion` metrics, `::next` follow-up pills, `PinnedPrompt`, Liquid Glass `ComposerBar` with `+` `ComposerPalette` (Photos, Camera, Files, Skills, Commands, Shortcuts), and redesigned glass approval cards.
- Muse-inspired Living `Spaces` with routine context filters (`Morning`, `Work`, `Weekend`, `Travel`), interactive checklists, metrics, and chat-driven Space creation backed by Moltis projects and GraphQL.
- `Routines` hub surfacing Moltis Heartbeat, scheduled Crons, connected Channels, MCP servers, Memory index status, and Skills.
- Full-screen Voice `TalkView` with reactive waveform orb, live captions, Passive Note Capture mode, and `PersonaStudioView` for editing assistant identity, theme, Voice Wake, and `SOUL.md`.
- One-tap DigitalOcean VM deployment directly from iOS (RFC 7591 + PKCE OAuth or Keychain API token, Ubuntu 24.04 + Caddy Let's Encrypt HTTPS + Docker sandbox cloud-init, live step-by-step progress with Dynamic Island Live Activity, post-deploy LLM provider onboarding, and droplet management/destroy).
- Pin chats and organize them into shared projects from the chat list. New projects need only a name.
- Pair with Moltis Desktop on iOS 26 or later through Sheprd Relay, compare codes on both devices and reconnect using device-only Keychain credentials.
- Attach a file from Files, preview its name and size, and see attachments in restored chats.
- Group local alerts by server and conversation, and clear resolved approval notifications.
- Review the fingerprint, relays and expiry of a Moltis v1 invitation from Camera or Paste on the connection screen.
- Allow once or deny pending commands in the owning conversation. Opt into local reply and approval notifications in Settings. Tapping a notification opens that saved server and session.
- Switch saved servers from the sessions drawer and reopen each server’s last conversation after reconnecting.

- Initial iOS app with full chat, session management, and Live Activities
- WebSocket RPC client for real-time chat streaming (protocol v3)
- GraphQL client for sessions, models, and server status queries
- API key authentication with Keychain storage
- Multiple saved server connections
- Live Activity on Lock Screen and Dynamic Island showing AI progress
- Tool call banners with SF Symbols for bash, read, write, search, browse
- Session list with search, create, and delete
- Model picker grouped by provider
- Theme colors matching macOS app and web UI
- Connect screen links each discovered server to CA PEM download (`/certs/ca.pem`) and includes in-app iOS trust-install steps
- Nearby servers now auto-check TLS trust and show a prominent CA download button only when trust is missing
- Connection checks now show explicit setup guidance when remote auth is incomplete, available sign-in methods are missing, or GraphQL is disabled
- Passkey sign-in support in the iOS companion app (WebAuthn assertion flow + API key bootstrap), with password/API-key fallbacks
- Chat now includes explicit keyboard dismissal controls (Done key, scroll-to-dismiss, tap-to-dismiss) so tab navigation remains reachable
- Connection banner now reports server drop/retry state with automatic WebSocket reconnect attempts
- Chat now has a ChatGPT-style top bar with large model/provider pill, top-right settings button, and a left slide-out sessions drawer
- Removed the bottom tab bar so chat is the single root screen, with sessions/settings accessed from the top controls
- Refined chat controls: larger send/stop action button and redesigned connection banner card with richer status details
- Settings now includes optional location sharing, with iOS permission/status handling and real-time GraphQL mutation updates to `agents.updateIdentity`
- Thinking text display (italic orange caption) shown below tool call banner while streaming
- Peek session support via `chat.peek` RPC with `PeekResult` model (active state, thinking text, tool call names)
- Abort broadcast handler (`aborted` event) that cleans up streaming state and Live Activity

### Fixed

- New session creation now uses a generated `session:<uuid>` key with `sessions.switch` flow (matching web) instead of calling removed RPC method `sessions.create`
- Model loading query now matches current GraphQL schema (`models.list { id name provider }`) and logs detailed GraphQL/RPC diagnostics to Xcode console
- Connect actions (`Check Connection`, `Login & Connect`, `Connect with API Key`) now render as standard prominent buttons
- Removed the custom keyboard accessory dismiss button in chat to prevent overlap with the send control
