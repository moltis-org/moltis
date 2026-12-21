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
| **All-in-One** (`default`, `local-daemon`) | `Moltis.app` / `moltis-desktop-*.AppImage` | Bundles & manages a local `moltis` OS background service (`launchd` / `systemd --user`), plus native local terminal & remote servers | Primary workstation running Moltis locally and/or remotely |
| **Remote Assistant** (`--no-default-features --features remote`) | `Moltis Remote.app` / `moltis-remote-*.AppImage` | Never compiled in or started; connects only to remote Moltis servers over HTTPS, LAN mDNS, or SSH tunnels | Lightweight native remote-control client for laptops/workstations talking to a server or homelab |

You can also preview Remote Assistant mode at runtime with
`MOLTIS_DESKTOP_MODE=remote`.

## Building with Sheprd Relay

The All-in-One app can bundle the independent Unix transport. Use a local
Sheprd checkout containing revision `137fec72cbeac8459009d87b2e22e0b7b372b632`,
Python 3.12+ and Rust 1.99.0. The builder reads that revision from Git and
uses the relay interoperability lockfile. For a universal app, build both
architectures with `--target` and combine the two helpers with `lipo`.

```sh
python3 -B scripts/relay-smoke/build_host.py "$SHEPRD_CHECKOUT" "$PWD/target/moltis-relay"
DESKTOP_RELAY_BIN="$PWD/target/moltis-relay" scripts/package-desktop-macos.sh
```

Choose **Use this Mac** and open **Remote access** during model setup, or
open **Settings → General → Remote Access** later. See [pairing and access
limits](remote-access.md#sheprd-relay). Builds without the helper still offer
Tailscale. The Remote Assistant does not host a relay.

## Installing

For previews from `main`, choose a [beta build](installation.md#beta-builds)
from [GitHub Releases](https://github.com/moltis-org/moltis/releases). Use the
`moltis-desktop-` files for the All-in-One app. The separate Swift app has no
`desktop-` prefix.

### macOS

Open the signed, notarized `moltis-desktop-<version>-macos.dmg`. In the
installer window, drag **Moltis** along the arrow to the
**Applications** shortcut. Eject the image and open Moltis from
Applications. The universal app includes the daemon and offers to install
it as a per-user background service on first launch. The same app is also
available as a ZIP.

The separate Swift client also uses the name `Moltis.app`. If you keep both
apps, rename one in Finder before dragging the other into Applications.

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

Both AppImages use the host's `ffplay` for voice playback. Install FFmpeg
with `ffplay` on your `PATH` and restart Moltis. Without a player, the
reply toolbar shows installation help in place of the voice control.
Other chat actions work without FFmpeg.

## Building & Development

The desktop app lives in `apps/desktop`, a separate Cargo workspace pinned to
Rust 1.100.1 like Moonframe and Sheprd. The gateway and formatting tools
use the repository's nightly toolchain.

```bash
# Run with live-reloading Luau mods from apps/desktop/app/
# All-in-One also builds the web assets and stages the daemon beside the client.
just desktop-run                  # All-in-One mode
just desktop-remote-run           # Remote Assistant mode

# Validate all mods, providers, and components headlessly in both modes
just desktop-check

# Lint & test both feature sets
just desktop-lint
just desktop-test

# Package bundles
just desktop-package-macos        # All-in-One app and DMG in apps/desktop/target/bundle/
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

### Bringing in Moonframe and Moonbase improvements

From the Moltis repo root (Python 3.11+), use the same Moonframe checkout for
the desktop framework, Watch frames and Moonbase, the Knowledge app:

```bash
just moonframe-local          # run Desktop against ../moonframe, including uncommitted edits
just moonframe-local test     # Knowledge, replies and sidebar tests against that checkout
just moonframe-local check    # validate the desktop UI without opening a window
just moonframe-update         # after pushing, pin all three crates to GitHub main
just moonframe-update my-branch  # or pass a published branch or full commit SHA
```

Set `MOONFRAME_DIR` to use another local checkout. Local runs use Cargo path
patches and a separate lockfile under `apps/desktop/target/moonframe-local/`.
Rerun after changing embedded Luau or Rust. Ordinary builds still use the
committed pins.

The update command uses the desktop toolchain, tests the new revision and
restores the manifest on failure. On success, review and commit **both**
`apps/desktop/Cargo.toml` and `apps/desktop/Cargo.lock`. It never pushes.
Moonbase's editor, index, Journal and Workspace come from upstream. For changes
to `components/library-view.luau` or `provider/provider.toml`, compare the
upstream changes with the Moltis overrides under `apps/desktop/knowledge/`.

### Verifying SSH reconnect on macOS

To test a staged app's daemon without launching its UI, run the following
from the repository root with OpenSSH, `jq`, Python 3 and OpenSSL available.

```bash
scripts/check-ssh-handoff.sh "" "$PWD/apps/desktop/target/bundle/Moltis.app/Contents/MacOS/moltis"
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

On a fresh All-in-One installation, choose **Use this Mac** (**Use this
computer** on other platforms). Moltis starts the local service in the
background with the bundled executable. No separate CLI installation is needed.

On macOS, the welcome screen opens in a compact window. Continuing to the
numbered setup steps or chat restores the previous window size.

The numbered setup screens follow the web wizard. Security appears when
sign-in needs attention, Import when Moltis finds a supported installation,
and Voice when the gateway supports it. Import copies only the categories you
select when you click **Import selected**.

Choose an AI provider or local model, review skills and remote access, and
connect any messaging channels you want. In **Identity**, enter both names
and customize the assistant’s emoji and personality. Click a row in **Summary**
to edit that choice, then return directly to the review.

Choose **Start chatting**, or **Finish setup** if you skipped the provider.
You can add one later in Settings. Desktop and the web app share the same
profile and setup status. Closing the window before finishing leaves setup
available on the next launch. Changes already saved to the gateway, including
imports and skill switches, take effect immediately.

If you already completed setup in classic Moltis, Desktop opens your existing
profile. To start fresh without resetting it, open **Server → Servers &
Connection…** (⇧⌘S) and choose **Set up a new assistant**. Once created,
the separate profile appears in the server list as **Moltis Desktop**.

If the local installation requires sign-in, All-in-One on macOS offers two choices.

- **Set up a new assistant** starts the bundled gateway on a separate loopback
  port and opens native onboarding. No existing Moltis password is needed.
  The new assistant keeps its settings, chats and credentials in
  `~/.moltis/desktop-instance/` by default. The original installation stays intact.
- **Use existing Moltis** lets you sign in to access your existing chats and
  settings. Desktop stores an API key in the system keychain.

Desktop remembers your selection. Switch between **This computer** and
**Moltis Desktop** in **Servers**. Closing the app leaves the service running.
Use **Servers → Stop Daemon** for the selected local server. The separate
desktop service starts again when Desktop reconnects after you log in to macOS.

If startup is interrupted, reopen the app. If a connection error appears,
choose **Retry** to check for a running service. If the service is still
offline, choose **Use this Mac** to start it again.

Desktop and its setup wizard follow your system appearance by default.
Choose **System**, **Light**, or **Dark** under **Settings → General → Appearance**.
**View → Toggle Dark Mode** (⌘⇧L) sets a fixed appearance. Choose
**View → Appearance → System** to follow macOS again.

When the local service has no models, choose **Set up a model** in chat to
open **Settings → AI Providers**. Configure a provider or a local model and
return to chat. Saving a provider refreshes the model picker automatically.
The key field clears on submission, cancellation or a server change. If a
save fails, re-enter the key before trying again.

To use another machine instead, choose **Connect to Remote Server** to open
**Servers** (`⌘⇧S`) without installing a local service.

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

## Watching a virtual Mac

With an admin connection to a gateway that supports session-bound guest
controls, select a chat and choose **Watch**. The panel checks the selected
session's guest. On the local All-in-One Mac, compatible guest agents and
helpers provide a scaled preview in memory. Watch requests the next
frame a quarter second after each completed refresh. Remote connections
and older guests keep the slower PNG view. Neither view sends a continuous
feed to the model.
Screen capture requires the guest agent and Screen Recording permission
inside the virtual Mac. **Refresh** checks again after a failure. **Close
Watch** stops observation without changing who has control.

You can continue chatting throughout setup. Opening Watch only checks
status. Each lifecycle action requires a separate click.

- **Install** uses a compatible macOS restore image (IPSW) already on the
  guest host. Watch shows progress and offers **Cancel installation** once
  the installer is active. Closing Watch leaves installation running.
- **Start** boots the installed guest. Both Install and Start require a
  current disk space check from the host. Start does not require an IPSW.
- **Stop** asks macOS to shut down normally. Wait for the stopped status
  before starting again. Watch never forces a power-off.

If the virtual Mac helper is unavailable, install or update it on the host.
If an input goes unacknowledged, Watch keeps the display available and blocks
further control. Stop and start the virtual Mac before resuming.

If the host cannot verify a prerequisite, Watch explains what to check.
Use **Refresh** after resolving it. If an installation is interrupted,
check the status and choose **Install** to try again. A completed
installation stays available for **Start**. Watch never retries a
lifecycle action automatically.

Use **Take control** to pause agent input and **Return control** to let the
agent resume. These buttons transfer ownership. They do not send host
keystrokes or pointer events. Changing chats or servers, or reconnecting,
closes the panel. Open Watch again for the new connection.

On a local Mac with a current helper, choose **Take control** and then
**Open private console** to interact directly with a running guest. This
works without the guest agent or installer. Watch hides the display while
the console is open. Close the window to resume Watch. You still have
control until you choose **Return control**. Authorize a new turn to let
the model act again. Remote connections cannot open a local window.

When you have local control and the guest booted with the
diagnostic installer attached, **Open setup console** opens a separate
private window. Complete setup and grant permissions inside the guest.
While that window is open, Watch hides the screen and handback is blocked.
Close the console, confirm the updated status, then return control.

The desktop calls `sessions.switch` on the same admin WebSocket used for
guest requests. Each request also carries `expectedSession`. The setup
console is available only through the local signed helper. Older gateways
that reject the session guard must be upgraded.

### Give the model one guest turn

In a private, idle Moltis chat, open **Watch** and wait for the running
virtual Mac's screen. When the agent has control and the gateway supports
`guest.send`, choose **Use guest for this turn**. Review the screen first.
The model can receive screenshots and use the virtual Mac's keyboard and
pointer during this turn. Keep secrets out of the prompt and off the screen.

Both Screen Recording and Accessibility must be enabled inside the guest.
If the permissions check fails before dispatch, Watch keeps the draft in
this chat. Restore permissions and choose **Check permissions**. You must
still choose **Send guest turn** to send it.

Write the task in the separate field and choose **Send guest turn** or
**Cancel**. The ordinary chat composer stays available and never grants
guest access. Changing the chat, server, connection or guest control clears
the guest draft. The desktop rechecks the private chat, agent permissions
and control generation before sending. It never retries or redirects the
task to the host. If delivery is uncertain, check the conversation first.
Refresh Watch to authorize another turn.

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

## Coding agents

Open **Settings → Agents → Coding Agents** to install ACP coding agents on
the connected gateway and sign them in. The gateway runs every agent and
login command. The app never starts them on your computer, so the same
screen works for **This computer** and for a remote server.

Agents with a subscription come first under **Memberships**: Codex
(ChatGPT Plus/Pro), Claude (Pro/Max), Antigravity (Google AI Pro/Ultra),
GitHub Copilot, Kimi and Muse. **Other agents** follow, such as Gemini CLI
(API key only) and OpenCode. Each row shows the installed version and a
state: signed in, needs sign-in, not installed, installing or install failed.

- **Install** runs the gateway's pinned recipe. The row shows each step
  while it runs. If it fails, the row shows the reason and **Retry**.
  Agents that cannot be installed from a client, such as Antigravity, show
  what to run on the host instead.
- **Sign in** lists the agent's methods. A browser method opens the
  sign-in page. A device code is shown large with **Copy code**. When the
  agent asks for an authorization code or an API key, paste it into the
  masked field and choose **Submit**. The field clears as soon as it is
  sent. **Cancel** stops a sign-in that is still waiting.
- Rows update live from the gateway's `external_agents.changed` events.
  While an install or sign-in runs, the app also checks every 1.5 seconds.

**Settings → AI Providers** shows the same **Memberships** list first.
Below it, **Use a membership as a model provider** signs Moltis's own
assistant in to ChatGPT or GitHub Copilot. With a remote gateway, the
browser may end on a page that cannot load after you approve access. Copy
that page's full address into **Finish signing in** and choose **Finish**.

Installed ACP agents also appear under **ACP agents** in the chat model
picker. Choosing one binds the current chat to that agent. Choosing a
normal model unbinds it. If the bound agent is not signed in, or its last
error asks you to sign in, a card above the message box offers the same
sign-in methods and a link to **Coding agents**.

An older gateway without these methods shows **Update Moltis on your
gateway** and a read-only list of the agents it reports. Demo Mode
simulates the catalog, installs and every sign-in method. See
[External Agents](external-agents.md#install-and-sign-in-agents-remotely)
for the gateway side.

## Desktop windows

To start a chat, click **+** beside **Recents**, choose **New chat**,
or press ⌘N. Use the arrows above the Moltis menu to revisit chats, or
open the menu to switch servers. Search (⌘F) filters titles and previews
as you type. Press Enter to search message history. The filter beside
Search shows unread or running chats.

**Activity** shows running conversations, approvals, and pending channel
requests reported by the gateway. Click its heading to collapse it. Right-click
a chat or use its **…** menu to pin, rename, move, or archive it. The gateway saves
pins and project membership for all clients using that installation. The
desktop app imports its existing local pins when it connects to an upgraded
gateway. Folder expansion stays local. Use **More → Archived chats** to restore
a conversation.

Choose **+** beside **Projects** and enter a name to group chats. A directory
is optional. Without one, project instructions still apply, but Moltis loads no
repository context, runs no worktree hooks and does no project code indexing.
Deleting a project keeps its chats and pins. Use the chat header on the web,
the chat context menu on iOS or macOS, or **⋯** on Android to organize chats.
Restricted relay connections can see pins on eligible chats. They cannot edit
organization or access project-bound chats.

For API clients, `projects.upsert` accepts `{"label":"Travel"}` and returns an
ID. Send `sessions.organize` with a chat `key` and `pinned`, `projectId`, or
both. Set `projectId` to `null` to remove membership. This method requires
operator write access. The chat list and session events include both fields.

Open **Settings** at the bottom of the session list or press **⌘,**. Workspace management, integrations, servers, and diagnostics share this window. Closing it returns you to your conversation. **⌘6** opens Terminal in its own window.

## Knowledge

Open **Knowledge** in the sidebar, command palette, or **Workspace → Knowledge**
menu—including when the local daemon is stopped or before signing in. Library
searches and edits Markdown and shows backlinks, unlinked mentions and an
outline. Journal has daily notes and quick capture; Workspace has a file tree
and tabs. **Back to chat** (or **Back**) returns to the previous view.

The personal vault lives in `Knowledge/` under the desktop's Moltis data directory,
not on the selected gateway. All profiles on this computer share this vault. Back
up the files, not the rebuildable search index. Knowledge is separate from agent
Memory. Selecting a remote server does not sync the vault.

Choose **Save to Knowledge** below a completed answer or the book in the chat
header. Review the summary, reply or loaded conversation, edit the title, Markdown,
folder and tags, then choose **Save note**. The reply and transcript modes use
local text, excluding reasoning and tool output. A duplicate name gets a numeric
suffix. **Open note** shows the result. The optional conversation link works when
the original server is selected and the chat is still listed there.

**Generate summary** sends the loaded conversation to the displayed server and
selected model. **Ask Moltis** uses the open note, not the whole vault: review the
question, target server and model, and Markdown, then choose **Send**. Both
actions stream their answer in a separate chat on that server, which may retain
the content. Cancel before sending to keep it local, or stop waiting to cancel an
in-flight run. Neither action automatically writes an answer to the vault.

## Interactive replies

Open **⌘K → Enter Demo Mode → Morning Engineering Digest** to try an
interactive answer offline. Choose **Open card**, switch channels, then use
**Add to draft** to review a selection in the composer. Suggested follow-ups
also replace the draft. You decide whether to send it. The copy control
copies the original Markdown, including any component source.

Use **Retry** under a finished answer to send **Try again**, **Add details**
or **More concise** as a follow-up in the current chat. Your draft stays in
the composer. **Fork into new session** opens a copy through the selected
answer when the gateway supplies its history position.

With speech enabled, **Voice it** generates and plays audio. Use **Stop voice**
to interrupt playback or **Play voice** to replay a saved clip. Desktop uses
the system audio player on macOS and `ffplay` on other platforms.
When the server collects feedback, use the thumbs to rate a reply. Click the
selected thumb again to withdraw the rating.

Desktop advertises `richReplies: true` on each `chat.send` request. The
daemon includes formatting instructions for that turn without modifying the
user's text. Older daemons can still display replies written in this format.
Only completed assistant answers gain controls. A code example inside a
Markdown fence stays code.

````text
:::progress Delivery
percent: 67
step: Two of three messages delivered
:::

::button[Read the docs](https://docs.moltis.org)
::next Check the remaining delivery
````

Action buttons accept HTTP(S) links and an optional UTC expiry such as
`{expires=2030-01-01T00:00:00Z}`. Both `::button` and `:::button` work.
Use `:::modal` or `:::urgent` with a `choices: A | B` line for inline choices.
The reader also supports `:::progress`, `:::diff`, `:::runbook`, `:::spotlight`,
`:::slam`, `:::gentle`, `:::loud`, and `:::ink`. Close each block with `:::`.

A `sheprd-luau` fence can return a `sheprd.mod` with `init`, `update` and
`view`. Use `require("@sheprd/ui")` for cards, charts, tables, fields and
buttons. **Open card** runs the module in Sheprd's in-memory Luau sandbox.
Each card has a 2 MiB memory budget, a per-call execution limit and up to
400 UI elements. Moonframe draws the validated controls. The module has no
access to host topics, network, filesystem, shell or Moltis commands.
Desktop retains the 16 most recently used cards in memory.
A `sheprd.send(summary, data)` result is offered for
review. Never enter credentials into an assistant-generated card. Use
Settings for sign-in and provider keys.

## Full Workspace Parity

Moltis Desktop includes native views for the entire Moltis Web surface:

- **Chat (`⌘1`)**: Moonframe's ACP `agent-chat` interface with streaming
  markdown, syntax-highlighted code blocks, collapsible thinking/reasoning,
  grouped tool call cards with paginated outputs, inline session rename, agent
  switching, fork, compact, share links, context window meter, model picker,
  Slide-in **Session Inspector** (raw prompt & full context), and cross-page
  **Command Approval** banners with macOS Dock badge & Menu Bar status item.
  When multiple agents are available, switch agents next to the model picker
  below your draft while the chat is idle. Type `/` for commands or use
  Shift+Enter to add a line.
  Choose **Review in Chat** to see the complete command in its session before approving it.
- **Workspace**:
  - **Agents (`⌘2`)**: Persona CRUD, workspace file editor (`SOUL.md`,
    `AGENTS.md`, `TOOLS.md`, etc.) with Markdown preview, presets & modes, and
    [coding agents](#coding-agents) with install and sign-in.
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
  - **AI Providers (`⌘9`)**: Provider API keys, OAuth flows, custom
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
| `⌘1` – `⌘9` | Open Chat, Agents, Projects, Skills, MCP, Terminal, Channels, Crons, or AI Providers |
| `⌘,` | Open Settings |
| `⌘⇧S` | Open Servers & Connection |

## Protocol & Architecture

The Rust host registers a `MoltisProvider` (`apps/desktop/src/provider/`) that
speaks WebSocket RPC v4 via `moltis-client` / `moltis-protocol` alongside
authenticated HTTP REST (`/api/*`), projecting session transcripts, models, and
command approvals into Moonframe's reactive state tree. UI pages live as hot-
reloadable Luau mods in `apps/desktop/app/mods/` and reusable components in
`apps/desktop/app/components/`.

### Virtual Mac session control (developer preview)

Before installation, stage a compatible Apple restore image as `<data_dir>/virtual-mac/restore.ipsw` on the guest host. The signed helper checks this local file with Virtualization.framework and reports `restoreReady` in `guest.status`. Status works before the first boot. Missing or unsupported media keeps Install disabled. No download occurs.

For a new Mac, plan for 32 GiB of additional guest storage and 10 GiB of temporary extraction space. An installed Mac needs an estimated 4 GiB of additional space to start. These are estimates for sparse disk growth. Existing restore media is already included in used space. Check `diskReadiness.ready` before either action. The supervisor checks available space again while reserving the guest.

If `guest.status` reports `waitReason=helperUnavailable`, check that the running gateway and its signed helper belong to the same current desktop bundle. For `diskCapacityUnknown`, check storage access on the host. If `inputUncertain=true`, a previous input may have reached the guest. Keep watching, stop the guest and restart it before attempting another turn or control transfer. Never replay the input automatically.

On Apple silicon, the gateway can start a separately signed virtual Mac helper for the current session. Every gateway `guest.*` request requires `expectedSession` matching the selected key. A reconnecting client selects the same session and calls `guest.status` to recover its boot ID, lease and input owner. Taking control rotates the input generation. Returning control keeps the guest running with the same apps and tabs. Model input requires an agent inside the guest. The local private console uses the virtual keyboard and pointer directly. On supported hosts, Watch calls `guest.preview` with the selected `expectedSession` and current `generation` for each scaled frame. Closing Watch stops those calls. [Helper build and RPC reference](https://github.com/moltis-org/moltis/tree/main/apps/virtual-mac)

After guest setup, an administrator can authorize one native chat turn on the active WebSocket with `guest.send`. Send `{"expectedSession":"work","generation":"<current UUID>","message":"Open Preview inside this Mac"}` using the generation from `guest.status`. The agent needs both guest permissions and control of the running Mac. Keep the private session selected. This turn exposes only the policy-filtered `virtual_mac` tool. Choose a vision-capable model to receive guest screenshots and keep sensitive content out of the guest. Text-only models receive a notice to stop.

A busy session rejects the request. Take control to interrupt the agent. An input already in progress finishes before the transfer. Returning control invalidates the previous grant. Refresh status and explicitly start a new turn to continue. Never replay a failed input automatically.

For first login, use the [local setup console and guest installer](https://github.com/moltis-org/moltis/tree/main/apps/virtual-mac#first-login-and-guest-only-permissions) in a developer bundle with the agent disk. Take control before opening the console. Inside the guest, complete Setup Assistant, install Moltis Guest Agent from the read-only disk and grant it Accessibility and Screen Recording there. Keep the host's permissions unchanged. Closing the console leaves human control in place until you explicitly return it. Open Watch to check the guest screen and permissions before authorizing a turn.

If you use a Sheprd image, the installed v1 guest agent must report the display width, height and scale along with both Mac permissions. Watch and the gateway reject screenshots whose PNG dimensions disagree with the guest reply. The guest agent’s shell commands are unavailable to the chat tool.

## Troubleshooting

- Verbose logs: run with `MOLTIS_DESKTOP_LOG=debug`.
- Headless UI validation: run `just desktop-check`.
- Screenshots for bug reports: build with `--features capture` and set
  `MOLTIS_DESKTOP_CAPTURE=/path/to/shot.png`.
