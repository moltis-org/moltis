# Desktop App

Moltis Desktop is a native client built with [Moonframe](https://moonframe.dev)
(Rust + GPU-accelerated UI + Luau mods) offering full feature parity with the
Moltis web UI.

When running locally, the app **always talks to an independent background
`moltis` daemon** instead of embedding one in-process: closing or quitting the
app never stops `moltis`, so your channels, cron jobs, webhooks, and other
clients keep running uninterrupted.

```mermaid
flowchart LR
    App[Moltis Desktop / Remote] -- "WSS /ws/chat + REST /api/*" --> Local[(moltis background service)]
    App -- "HTTPS (LAN, Tailscale, TOFU pin)" --> Remote[(moltis on another machine)]
    App -- "ssh -L → 127.0.0.1:port" --> Tunnel[(moltis behind SSH)]
```

## Two Modes

One codebase in `apps/desktop/` builds two native apps:

| Mode | Build / Package | Local Daemon | Best For |
| --- | --- | --- | --- |
| **All-in-One** (`default`, `local-daemon`) | `Moltis Desktop.app` / `moltis-desktop-*.AppImage` | Bundles & manages a local `moltis` OS background service (`launchd` / `systemd --user`), plus native local terminal & remote servers | Primary workstation running Moltis locally and/or remotely |
| **Remote Assistant** (`--no-default-features --features remote`) | `Moltis Remote.app` / `moltis-remote-*.AppImage` | Never compiled in or started; connects only to remote Moltis servers over HTTPS, LAN mDNS, or SSH tunnels | Lightweight native remote-control client for laptops/workstations talking to a server or homelab |

You can also preview Remote Assistant mode at runtime with
`MOLTIS_DESKTOP_MODE=remote`.

## Installing

### macOS

Each release attaches a signed, notarized universal app bundle:

- `Moltis Desktop.app` (All-in-One) — includes the `moltis` daemon binary.
  Unzip it, move it to **Applications**, and open it. On first launch, the app
  offers to install the bundled daemon as a `launchd` background service and
  connects automatically.
- `Moltis Remote.app` (Remote Assistant) — lightweight remote-only client with
  no local daemon.

### Linux

Each release attaches AppImages for `x86_64` and `aarch64`:

```bash
chmod +x moltis-desktop-*.AppImage
./moltis-desktop-*.AppImage
```

It runs on X11 and Wayland and requires a Vulkan driver, `libxkbcommon`, and
`fontconfig` (installed by default on desktop distributions). Because an
AppImage mounts at a temporary path on each launch, All-in-One mode copies its
bundled daemon to `~/.moltis/bin/moltis` and installs the background service
from there.

## Building & Development

The desktop app lives in `apps/desktop`, a separate Cargo workspace (using the
toolchain pinned in `apps/desktop/rust-toolchain.toml`):

```bash
# Run with live-reloading Luau mods from apps/desktop/app/
just desktop-run                  # All-in-One mode
just desktop-remote-run           # Remote Assistant mode

# Validate all mods, providers, and components headlessly in both modes
just desktop-check

# Lint & test both feature sets
just desktop-lint
just desktop-test

# Package bundles
just desktop-package-macos        # All-in-One: apps/desktop/target/bundle/Moltis Desktop.app
just desktop-package-remote-macos # Remote:     apps/desktop/target/bundle/Moltis Remote.app
just desktop-package-linux        # All-in-One: apps/desktop/target/bundle/moltis-desktop-*.AppImage
just desktop-package-remote-linux # Remote:     apps/desktop/target/bundle/moltis-remote-*.AppImage
just desktop-open-macos           # Package All-in-One release bundle and launch it
```

`scripts/package-desktop-macos.sh` and `scripts/package-desktop-linux.sh`
accept `DESKTOP_MODE=local|remote`, `DESKTOP_UNIVERSAL=1` (macOS),
`DESKTOP_SIGN_IDENTITY` (macOS), `DESKTOP_TARGET`, `DESKTOP_DAEMON=0`,
`DESKTOP_DAEMON_BIN`, and `DESKTOP_DAEMON_FEATURES`. See each script header for
details.

On Linux, building from source needs development headers for GPUI's backends,
for example on Debian or Ubuntu:

```bash
sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-xcb-dev libxcb1-dev libfontconfig-dev libfreetype-dev libvulkan-dev
```

## Connecting & Daemon Management

On startup the app reconnects to the last server you used (or **This computer**
in All-in-One mode, reading `moltis.toml` and honouring `MOLTIS_CONFIG_DIR`).

In All-in-One mode, if no local daemon is running yet, the app prompts **Where
should Moltis run?**:

- **Start / Install Local Daemon** installs `moltis` as a user background
  service (`launchd` on macOS, `systemd --user` or portable supervisor on Linux)
  and connects as soon as it is ready. Closing the app leaves the daemon
  running; use **Servers → Stop Daemon** (or `moltis service stop`) to stop it
  explicitly.
- **Connect to a Remote Server** opens **Servers** (`⌘⇧S`) without installing
  anything locally.

When a locally installed daemon is already configured, the app restarts it via
`moltis service restart` (preserving Homebrew or cargo installations) and only
reinstalls if a previously bundled app binary was moved or deleted. If a newer
bundled daemon is available after an upgrade, a banner offers **Restart
daemon** without interrupting in-flight work.

The **Servers** screen (`⌘⇧S`) manages:

- **This computer** (All-in-One mode): start, restart, or explicitly stop the
  local background service.
- **Saved servers**: Direct HTTPS or SSH-tunneled remote servers.
- **Nearby**: LAN daemons advertising `_moltis._tcp` via Bonjour/mDNS.

### Direct (HTTPS)

Enter `https://host:port`. Moltis daemons serve certificates from their own CA,
so the first connection displays the certificate's SHA-256 fingerprint for
verification and pins it (TOFU). If the certificate ever changes, the app stops
and asks you to re-verify before reconnecting.

Plain `http://` is only permitted for `localhost` so credentials are never sent
unencrypted over the network.

### SSH Tunnel

Enter an SSH destination (`user@host` or an alias from `~/.ssh/config`) and the
daemon's remote port. The app spawns your system `ssh` client (honouring your
SSH config, agent, and hardware keys) with a local port forward to remote
loopback and automatically reconnects with backoff if the tunnel drops.

```admonish note
Before a daemon's first-run setup is complete, loopback connections are trusted
without credentials. Because an SSH tunnel terminates on remote loopback, finish
setup (set a password) on any daemon reachable over SSH.
```

## Signing In

When a daemon requires authentication, sign in with its password or paste an
existing API key. With a password, the app exchanges it once for a scoped API
key (`operator.read`, `operator.write`, `operator.approvals`, `operator.admin`)
labelled `Moltis Desktop (<hostname>)`, saves it in your OS keychain, and
discards the password. You can revoke keys at any time under **Settings →
Security** or sign out from the **Servers** page.

## Connect a messaging channel

Open **Settings → Channels**. Check the server name and address. **Choose server**
opens the connection manager. After connecting, return to Channels and choose
**Add to** beside the destination name. Switching servers discards the draft.
The selected gateway stores web- and desktop-managed channels in its own
`data_dir()/moltis.db`. Enter the account ID first. Desktop masks credentials
and Advanced JSON (paste JSON on one line). Changing the account ID or
channel, opening **Choose server**, switching to another desktop workspace,
closing Settings, cancelling, or submitting the form clears both. Closing
Settings also closes the sender drawer. Reopen **Senders & OTP** to fetch
current codes. Switching focus to another app, resizing Settings, or refreshing
the model list preserves your draft. If a save fails, re-enter the private
values before retrying.

For Telegram, open **BotFather**, send `/newbot` (or use your existing bot),
then return to the same Moltis form and paste the token. Save the channel and
check the bot username reported by Telegram. An active Telegram account ID
or bot token cannot be added again on the same gateway. Use **Edit** to
change the existing account.

Choose **Message @username**, press **Start** in Telegram and refresh
Channels. A compatible gateway reports **Start received** on the selected
server when its bot receives the matching private message. The link uses
a single-use [Telegram Start parameter](https://core.telegram.org/bots/features#deep-linking)
that expires after five minutes or when that account stops. Refresh Channels
and open a new link if the check expires. Older gateways open the bot chat
directly, so send a DM there.

The receipt confirms inbound delivery only. With the default allowlist, open **Senders & OTP** for
that account and reply to the bot with the pending code. Send another message
and check that the configured model replies in Telegram.

Use **Refresh senders** to check for a new code. If you switch accounts or
servers, the drawer ignores late replies and clicks from the previous list.
**Approve** adds the sender to the selected account’s allowlist as a guest.

If you operate a Telegram manager bot, **Use my manager bot** opens Telegram’s
managed-bot creation screen with that username. The manager can retrieve the
child bot’s token. Return to Moltis manually and enter the **child** token.
Telegram delivers the [creation event](https://core.telegram.org/bots/api#managedbotupdated)
to the manager. The [creation link](https://core.telegram.org/api/links#managed-bot-creation-request-links)
has no callback to Moltis. Verify the manager in Telegram and keep its token
on the manager host. The Start receipt cannot establish manager ownership.

The desktop link opens the chosen provider’s form when the gateway offers it.
Older gateways may ask you to select the provider again. For WhatsApp, start
pairing in that form and scan the QR code
from **Linked Devices**. Matrix supports a homeserver access token or browser
sign-in through the wizard on compatible homeservers. The wizard also provides
Discord installation, Slack Events API and Teams webhook setup. Your browser
may ask you to sign in to the selected server. If sign-in opens chat, click
the wizard button in Desktop again. After setup, return to Channels and
refresh to check the connection status.

## Desktop windows

The main window shows the session list on the left and the selected conversation beside it. Use **New Chat**, filter recent sessions, or press Enter in the search field to search message history.

Open **Settings** at the bottom of the session list or press **⌘,**. Workspace management, integrations, servers, and diagnostics share this window. Closing it returns you to your conversation. **⌘6** opens Terminal in its own window.

## Full Workspace Parity

Moltis Desktop includes native views for the entire Moltis Web surface:

- **Chat (`⌘1`)**: Moonframe's ACP `agent-chat` interface with streaming
  markdown, syntax-highlighted code blocks, collapsible thinking/reasoning,
  grouped tool call cards with paginated outputs, inline session rename, agent
  switching, fork, compact, share links, context window meter, model picker,
  Slide-in **Session Inspector** (raw prompt & full context), and cross-page
  **Command Approval** banners with macOS Dock badge & Menu Bar status item.
  Choose **Review in Chat** to see the complete command in its session before approving it.
- **Workspace**:
  - **Agents (`⌘2`)**: Persona CRUD, workspace file editor (`SOUL.md`,
    `AGENTS.md`, `TOOLS.md`, etc.) with Markdown preview, presets & modes, and
    external ACP agents.
  - **Projects (`⌘3`)**: List, auto-detect, add/edit/delete, and context viewer.
  - **Skills (`⌘4`)**: Installed & bundled skills, category toggles, security
    scans with the scanner’s full report, git repos, and ClawHub search & install.
  - **MCP (`⌘5`)**: Stdio/SSE/HTTP MCP server configuration, live tools
    inspector, restart/enable/disable, and global timeout.
  - **Terminal (`⌘6`)**: Multi-tab native terminal in All-in-One mode (or quick
    launcher to the remote daemon's web terminal in Remote Assistant mode).
- **Automation & Integrations**:
  - **Channels (`⌘7`)**: Declarative forms for Telegram, Discord, Slack, Matrix,
    WhatsApp, Signal, MS Teams, and Nostr, plus an Advanced JSON escape hatch,
    and Senders / OTP allowlist approval (settings stored in
    `data_dir()/moltis.db`).
  - **LLMs & Models (`⌘9`)**: Provider API keys, OAuth flows, custom
    OpenAI-compatible providers, filterable model catalog with test/toggle and
    auto-detect, plus local `llama.cpp` models & Hugging Face search.
  - **Crons (`⌘8`)**, **Connectors**, **Webhooks**, and **Hooks**: Full CRUD,
    manual runs, delivery/run histories, and heartbeat configuration.
- **Operations & Settings**:
  - **Monitoring**: Live KPI tiles and sparklines over `/api/metrics`,
    `/api/metrics/history`, and usage/cost endpoints.
  - **Logs**, **Network Audit**, **Nodes & Sandboxes**: Live filtering, device
    pairing & revocation, sandbox container/image cleanup.
  - **Settings (`⌘,`)**: Profile, Environment Variables, Memory search, Security
    & API keys, Remote Access (Tailscale, NetBird, ngrok, Cloudflare), Voice &
    Imports, GraphQL, and a live `moltis.toml` editor with validation and
    restart.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘K` | Open global **Command Palette** (jump to any page, recent session, or action) |
| `⌘N` | New chat session |
| `⌘B` | Toggle sidebar |
| `⌘1` – `⌘9` | Open Chat, Agents, Projects, Skills, MCP, Terminal, Channels, Crons, or LLMs |
| `⌘,` | Open Settings |
| `⌘⇧S` | Open Servers & Connection |

## Protocol & Architecture

The Rust host registers a `MoltisProvider` (`apps/desktop/src/provider/`) that
speaks WebSocket RPC v4 via `moltis-client` / `moltis-protocol` alongside
authenticated HTTP REST (`/api/*`), projecting session transcripts, models, and
command approvals into Moonframe's reactive state tree. UI pages live as hot-
reloadable Luau mods in `apps/desktop/app/mods/` and reusable components in
`apps/desktop/app/components/`.

## Troubleshooting

- Verbose logs: run with `MOLTIS_DESKTOP_LOG=debug`.
- Headless UI validation: run `just desktop-check`.
- Screenshots for bug reports: build with `--features capture` and set
  `MOLTIS_DESKTOP_CAPTURE=/path/to/shot.png`.
