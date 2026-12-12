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

### Verifying SSH reconnect on macOS

To test a staged app's daemon without launching its UI, run the following
from the repository root with OpenSSH, `jq`, Python 3 and OpenSSL available.

```bash
scripts/check-ssh-handoff.sh "" "$PWD/apps/desktop/target/bundle/Moltis Desktop.app/Contents/MacOS/moltis"
```

The probe creates a loopback SSH server, a temporary gateway and a private
profile registry. It interrupts profile creation, then restarts the daemon
and reads the original labeled session through a fresh connection.

To simulate a sleeping laptop, the probe then kills only the SSH forward
while a chat task is running. Two temporary scripts are allowlisted for
local execution in the disposable gateway configuration. The first waits
for the connection to close. A one-shot schedule starts the second. Both
must finish before the client reconnects. Two fresh connections check the
original session, both command results, and a single completed scheduled
run without resubmitting work. No model provider or guest is needed.

The credential stays in memory. This checks the key handed to the
credential store and the saved profile, without exercising macOS Keychain.

The packaged app uses the default user keychain even with a temporary
`HOME` or `MOLTIS_CONFIG_DIR`. To test that final step, use a separately
approved disposable macOS login. Add a private gateway, label a session,
quit Desktop, restart the gateway and reopen Desktop. Confirm the same
profile and session reconnect without entering the key again. Remove the
test profile and revoke its disposable key. Leave the keychain search list
and default keychain unchanged.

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

**Restart** and **Stop** appear in Servers only while All-in-One is connected
to **This computer**. A saved SSH tunnel or direct connection to a forwarded
`127.0.0.1` port stays remote across reconnects, even if you name it
“This computer.” Select the built-in local profile to manage the service
on this Mac.

### Direct (HTTPS)

Enter `https://host:port`. Moltis daemons serve certificates from their own CA,
so the first connection displays the certificate's SHA-256 fingerprint for
verification and pins it (TOFU). If the certificate ever changes, the app stops
and asks you to re-verify before reconnecting.

Plain `http://` is only permitted for `localhost` so credentials are never sent
unencrypted over the network.

### SSH Tunnel

First verify the SSH host key fingerprint against a trusted source such as
the host's console. Connect once in your terminal with the exact destination
(`user@host` or a `~/.ssh/config` alias) to save the verified key. Desktop
requires a trusted host key on every connection. If the key changes, confirm
the new fingerprint with the host operator before updating your SSH trust.

For a general gateway, choose **SSH Tunnel**, enter the destination and the
daemon's remote port, and set **Remote TLS** to match the daemon. Desktop uses
the system SSH client with your SSH config, agent and hardware keys. It
forwards a local port to remote loopback and reconnects with backoff if the
tunnel drops.

```admonish note
Before a daemon's first-run setup is complete, loopback connections are trusted
without credentials. Because an SSH tunnel terminates on remote loopback, finish
setup (set a password) on any daemon reachable over SSH.
```

### Private gateway

For the [private Docker service](deploy-vps.md#private-service-for-moltis-desktop-over-ssh),
finish setup on the host first. Configure the host's vault recovery-key file
for unattended restarts. In **Servers → Private gateway**, enter the verified
SSH destination and a Moltis API key from that gateway. The default endpoint
is HTTP at `127.0.0.1:13131` on the remote host, reached over SSH.

Choose **Verify & Connect**. Desktop checks that anonymous access is denied
and the key is accepted before saving it to the OS keychain. It never mints a
new key during this step. If interrupted, repeat with the same destination,
port and key. Desktop reuses the saved profile ID and display name. Different
SSH aliases are separate destinations. If several old profiles already match,
select the intended one in Servers instead.

If another window is saving a server, wait for it to finish and try again.
If the selection changed in another window, review the refreshed list before
retrying. An interrupted key save keeps the reserved profile and leaves the
previous selection in place.

After an upgrade, reconnect with the existing saved profile. Its ID identifies the local keychain
entry (`moltis-desktop://<profile-id>`). The remote gateway keeps its credential
records, sessions and channel configuration in the `moltis-remote_state`
volume. A conversation is identified by its session key on that server.

### Review DigitalOcean compute costs

Open **Servers → DigitalOcean deployment review**. Enter a DigitalOcean
read token with `account:read`, `sizes:read` and `regions:read`, then choose a
region and size slug. Desktop checks the owner, regional availability and
hourly and monthly USD base rates. Additional usage and taxes can change the
bill. This screen cannot order a Droplet.

The saved estimate is shared across windows on this computer. Desktop writes
the account or team identifier, estimate and deployment UUID to
`<config_dir>/desktop/digitalocean/review.json`. The existing-host connection
has its own server profile ID. Desktop never saves the read token in the
review or sends it to a Moltis server.

Reopen a review to see the historical price. Discard the estimate and look it
up again for a current price or a different owner. Older estimates without an
owner remain viewable. Discard leaves a revision marker so a late lookup in
another window cannot restore the discarded estimate. Cancelling a lookup,
leaving Servers, closing Settings, switching servers or reconnecting clears
the token and closes the review.
Reopen it to see what was saved before the change.

If the saved record indicates a creation request may already have been sent,
Desktop keeps its original ID and disables discard. Choose **Check for existing
Droplet** with a token for the original DigitalOcean team or account with
`account:read`, `droplet:read` and `tag:read`. Desktop saves the Droplet ID
only when exactly one Droplet has the tag `moltis-<deployment_id>` and matches
the reviewed size and region. Even when a saved ID is visible, checking it
requires a fresh owner and resource match. A successful check confirms the
Droplet in the open review. Starting another check, closing the review,
switching servers or reconnecting clears that confirmation. Reopening the
review shows the saved ID only. A conflicting result cannot replace the
saved ID. If nothing is visible yet, check again later.
If the results conflict, inspect that tag in DigitalOcean before proceeding.
Recovery never retries creation. Keep the saved record until the outcome is
known.

## Signing In

When a daemon requires authentication, sign in with its password or paste an
existing API key. With a password, the app exchanges it once for a scoped API
key (`operator.read`, `operator.write`, `operator.approvals`, `operator.admin`)
labelled `Moltis Desktop (<hostname>)`, saves it in your OS keychain, and
discards the password. You can revoke keys at any time under **Settings →
Security** or sign out from the **Servers** page.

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
