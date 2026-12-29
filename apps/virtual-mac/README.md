# Virtual Mac supervisor

On Apple silicon, `moltis-virtual-mac` owns one Virtualization.framework machine. Desktop and daemon clients can exit independently. The guest and IPC endpoint live for the lifetime of the supervisor process. This executable is the local backend for the desktop integration under development.

## Embedding the host

The Swift package exports `MachineHost`. Link it into a dedicated, signed
macOS helper. The executable in `CLI/` is the Moltis adapter. It owns
`MOLTIS_*` values, restore media discovery, guest installer location, and
the setup instructions. The host library accepts an explicit resource
profile, private directory, session, capacity ledger and network policy.
Moltis uses `.nat`. A host that selects `.none` gets no virtual network
device during installation or boot. There is no guest or model switch for
changing that policy.

Call `preflight` or `serve` on the main thread. Use a short-lived client
process for `request` or `setup`. These entry points enter the checked
guest directory to support long socket paths. They change the process
working directory and must stay out of the desktop and gateway processes.
The wrapper sets a private umask and ignores SIGPIPE before handling IPC.

## Build and exercise the helper

```sh
swift build -c release --arch arm64 --package-path apps/virtual-mac --product moltis-virtual-mac
helper="$(swift build -c release --arch arm64 --package-path apps/virtual-mac --show-bin-path)/moltis-virtual-mac"
codesign --force --sign - --options runtime --entitlements apps/virtual-mac/helper.entitlements "$helper"
python3 apps/virtual-mac/test_supervisor.py "$helper"
```

The All-in-One DMG includes the arm64 helper on Apple silicon (macOS 14 or later). Universal bundles carry the same arm64 helper. Intel-only and Remote Assistant bundles omit it. Local-mode packaging places the helper at `Contents/MacOS/moltis-virtual-mac` and signs it before sealing the app. The virtualization entitlement belongs on the helper. The test uses independent short-lived clients, an invalid restore image, and a private temporary directory.

## Lifecycle contract

The daemon starts `serve` on demand. The helper takes a session-bound lease before install or boot and holds it through the final VZ stop callback. Supply an absolute path to a pre-created, user-owned 0700 directory for this guest. Pass the CPU count, RAM in MiB, logical disk capacity in GiB, and optionally a compatible local IPSW. Keep the process independent of the desktop client's standard streams and lifetime.

```sh
moltis-virtual-mac serve "$guest_dir" 4 8192 64 "$ipsw"
```

Use a second process for each operation. The numbers above describe a test allocation. The GuestCapacity ledger lives under the daemon data directory and reserves host slots and memory, including during install.

| Command | Effect |
| --- | --- |
| `install DIR` | Validates the local IPSW before reserving capacity and starting installation. Poll status for progress or failure. A retry replaces the partial installation. |
| `cancelInstall DIR` | Requests cancellation through the active Apple installer. The lease is held until its completion handler fires. |
| `boot DIR` | Opens the installed bundle and starts the VM. |
| `status DIR` | Returns one JSON snapshot, including supervisor ID, current boot ID, phase, installation progress and errors where applicable. |
| `shutdown DIR` | Requests a guest shutdown. A guest may ignore the request or ask for confirmation. |
| `poweroff DIR` | Immediately stops the VM, equivalent to disconnecting power. Unsaved guest work can be lost. Requires an explicit recovery decision. |

Standalone CLI clients can send a command name. Daemon-managed helpers accept a session-bound JSON command over the private Unix socket. The client closes its write side and reads one UTF-8 JSON reply to EOF. The supervisor locks the directory for its lifetime. The final `guest/` directory exists after successful installation. A running VM owns its virtio socket and guest display devices. A status reattachment confirms runtime identity. The active lease and control generation survive client disconnects. During takeover the command loop waits for the preceding guest action to finish, then advances the generation. Old queued input is refused after handback. If a sent input loses its acknowledgement, `inputUncertain=true` blocks further input, setup, transfers and agent turns. Observation and explicit shutdown remain available. Stop the guest and start it again before authorizing another turn. Older versions can omit this field.

## Installation and boot preflight

Use the same data directory, profile and session as the gateway. This one-shot command checks prerequisites without creating a guest directory, taking a lease, listening on a socket or opening a display.

```sh
MOLTIS_GUEST_DATA_DIR="$data_dir" MOLTIS_GUEST_SESSION="$session" \
  "$helper" preflight "$guest_dir" 4 8192 64 "$data_dir/virtual-mac/restore.ipsw"
```

A stopped gateway session uses this signed command until a supervisor owns the directory. The reply omits `supervisorID`. Idle supervisors refresh the same fields on every `status` request and keep their identity. Treat absent readiness fields as unavailable. A cold `waitReason=helperUnavailable` means the gateway could not verify or run the signed preflight. Check that the daemon and its sibling helper come from the same current app bundle. `diskCapacityUnknown` indicates a storage check failed in the helper.

- **Install** requires `installed=false`, `restoreReady=true` and `diskReadiness.ready=true`. The helper checks a readable, local, regular IPSW, rejects symlinks, loads the image with Virtualization.framework and checks host hardware and guest CPU and memory requirements. It repeats validation on install. `restoreError` describes missing or incompatible media. Final restore verification belongs to Apple's installer.
- **Boot** requires `installed=true` and `diskReadiness.ready=true`. The helper skips the IPSW check for installed guests.
- **Disk** reports the limiting volume after live reservations. A new installation budgets 32 GiB of physical guest growth and 10 GiB for the system temporary directory. A boot budgets 4 GiB of growth. The staged IPSW adds zero incremental bytes. These estimates include margin over observed builds and do not cap future writes. The 64 GiB logical disk stays sparse. A second check under the admission lock can still refuse an action with `disk` or `diskCapacityUnknown`.
- **Lifecycle** clients should include the latest generation for `shutdown`, `poweroff` and `cancelInstall`. The helper rejects a supplied generation after a lease change or control transfer.

Run `swift test --package-path apps/guest-capacity --jobs 1` and `swift test --package-path apps/virtual-mac --jobs 1 --filter PrerequisiteTests` for capacity and reservation checks.

## Gateway session RPC

An authenticated operator with admin scope selects a session with `sessions.switch`. Each `guest.*` request derives its session from that connection and **requires** `expectedSession` with the exact key displayed when the action was initiated. For example, select `{"key":"work"}` and send `guest.status` with `{"expectedSession":"work"}`. A mismatch or missing key fails before helper access. Refresh on selection changes. Do not replay an input on the new session. Local helper RPCs use their own `session` field. The daemon resolves its sibling `moltis-virtual-mac`, checks its signature and virtualization entitlement, and stores this session's bundle under `<data_dir>/virtual-mac/<SHA256(session key)>/guest`. A local compatible restore image may be pre-staged at `<data_dir>/virtual-mac/restore.ipsw`. Installation is a separate explicit request. The alpha launch profile reserves four CPUs and 8 GiB RAM, with a 64 GiB logical disk.

- `guest.status`, `guest.install`, `guest.cancelInstall`, `guest.boot`, `guest.shutdown`, and `guest.poweroff` return lifecycle state. A refusal can include `requestError` and `waitReason`.
- `guest.takeControl` and `guest.returnControl` also take the current `generation` UUID and return the new owner and generation.
- `guest.observe` takes `{"expectedSession":"work","input":{"op":"hello"}}` or `{"expectedSession":"work","input":{"op":"screenshot"}}`. The guest-side v1 agent listens on virtio port 7470. It needs guest Accessibility permission for input and Screen Recording permission for screenshots.
- `guest.preview` accepts only `expectedSession` and the current `generation` on the admin WebSocket. The local desktop uses it when the supervisor advertises `watchFrames` and guest v1 hello advertises `preview`. The helper creates a read-only `frame` request, bounded to 960 pixels on the longest edge at quality 70. The reply carries full display dimensions, a hash and a scaled JPEG. Watch validates the encoded size and JPEG dimensions before decoding, then confirms the same owner and generation before publishing. No preview enters the model tool schema. An unsupported peer keeps PNG observation. Refusal or corrupt data stops the refresh loop.
- `guest.humanInput` and `guest.agentInput` accept the owner's current generation and an `input` object with a `click`, `key`, or `type` operation. Send text in batches of up to 512 characters. Example payload: `{"expectedSession":"work","generation":"<uuid>","input":{"op":"type","text":"hello"}}`. The host sends only to the selected VM's virtio socket. An unreachable guest agent returns an error.

### One guest-only chat turn

With the installed v1 agent reporting both permissions, select a private native session on a live admin WebSocket. Read `guest.status` and confirm `phase=running`, `owner=agent` and `setupOpen=false`. Send `guest.send` with `{"expectedSession":"work","generation":"<current UUID>","message":"Open the downloaded PDF in Preview"}`. This returns ordinary chat run admission and uses chat events. Choose a vision-capable model. After tool replies, the model receives the latest guest screenshot. A newer screenshot replaces the previous one. Each encoded image URL must fit within 8 MiB. The prompt can contain up to 16 images totaling 16 MiB. The current message and latest guest screenshot take priority over earlier attachments. Older images are omitted from the prompt as needed without changing stored history. If the current message and screenshot alone exceed the limits, send fewer or smaller attachments. Text-only models receive a notice to stop. Keep secrets out of the guest.

The gateway checks the session record, connection and administrator scope on each operation. Only the native turn receives the trusted `virtual_mac` tool, subject to configured tool policy. No shell, host browser, session overlay, steering or queued grant is available. Example model calls include `{"input":{"op":"screenshot"}}`, `{"input":{"op":"click","x":90,"y":120}}`, `{"input":{"op":"key","key":"l","modifiers":["cmd"]}}` and `{"input":{"op":"type","text":"example.org"}}`.

The private helper command `agentTool` checks the original supervisor, boot, lease and generation at execution. Transfer waits for the previous input acknowledgement. A human takeover or handback invalidates the turn's guest access, including screenshots. Inspect the guest before explicitly authorizing another turn. An uncertain input requires a guest restart. Older helpers reject the command.

Run `swift test --package-path apps/virtual-mac --jobs 2 --filter ToolBindingTests` and `cargo test --locked -p moltis-gateway --lib --jobs 2 methods::services::guest` without starting a VM.

## First login and guest-only permissions

The helper advertises `privateConsole=true`. A local client can send the
session-bound `console` command with the current human generation even
without media. The `setup` command still requires installer media. Both
use `setupOpen` for privacy and rotate the generation on open and close.
Neither has a gateway method.

An Apple restore stops at Setup Assistant. The local setup view works before the guest has an account, a browser, or an agent. It uses the VM's virtual display and input devices. The supervisor does not open a window on install, boot, reconnect or a remote control transfer.

For an Apple silicon development bundle, stage the disk **before signing the outer desktop app**. The helper executable lives at `Contents/MacOS/moltis-virtual-mac`.

```sh
media="$app/Contents/Resources/MoltisGuestAgent.img"
scripts/build-virtual-mac-agent.sh "$media"
scripts/test-virtual-mac-agent.sh "$media"
```

The disk is raw HFS+ containing a diagnostic package with an ad hoc signed guest app. The test mounts it read-only without Finder, expands the package, checks the app signature and LaunchAgent, then constructs the actual read-only USB device and exercises the framed protocol. It does not install software. A development build without the disk can still boot. Check `installerAttached` after boot. If false, rebuild the bundle with the disk and boot again with the updated helper. A running supervisor keeps its current machine.

### What the person does

1. Select the intended session in the authenticated local gateway. Boot the guest, wait for `running`, and explicitly choose human ownership with `guest.takeControl` using the current `generation`. Confirm `owner` is `human`.
2. On the Mac running the helper, open the local console explicitly. Use the same data directory and exact session key as the gateway. This is a developer command. A remote WebSocket request cannot open this window.

   ```sh
   key_hash=$(printf %s "$session" | shasum -a 256 | cut -d ' ' -f 1)
   "$app/Contents/MacOS/moltis-virtual-mac" setup "$data_dir/virtual-mac/$key_hash" "$session"
   ```

3. Click inside **Virtual Mac setup**. Complete Setup Assistant inside the VM. For a disposable test create a new local guest user, skip Apple Account, migration and syncing, and keep credentials out of chat and the host clipboard. Do not change any host settings.
4. Inside guest Finder, select **Moltis Guest Agent** under Locations and run **Install Moltis Guest Agent.pkg**. Approve the installation with the guest administrator. If policy blocks the diagnostic package, stop and obtain an approved build. The package starts an Aqua LaunchAgent in the guest and loads it again at guest login.
5. In the **guest's** System Settings → Privacy & Security, allow **Moltis Guest Agent** in **Accessibility** for input and **Screen & System Audio Recording** for screenshots. Follow any relaunch prompt, or log out and back in inside the guest. Leave both permissions unchanged on the host.
6. Request `guest.observe` with `{"expectedSession":"work","input":{"op":"hello"}}` using your session key. Require version 1, `accessibility: true` and `screen_recording: true`. A reset connection means the guest service is unavailable. Check guest login and the installer. A denied operation returns `ok: false` with the permission name. There is no fallback to host input.
7. Close the console when ready. While open, it blocks remote screenshots, remote input and handback. Closing it leaves human control in place. Fetch `guest.status` again and explicitly call `guest.returnControl` with the **new** generation. Confirm the same boot and lease, and an agent owner. Closing and reopening the console invalidates previous generations.

The v1 agent only accepts the hypervisor peer on virtio port 7470. It has no TCP listener, command execution or clipboard operation. Coordinates are guest screenshot pixels. For interactive QA, open a disposable browser tab, take control, return it with the same tab visible, then open a downloaded PDF in guest Preview. A normal chat turn has no automatic access to the virtual Mac.

## Guest protocol boundary

The Swift supervisor owns the VM, virtio connections and session lease. Moltis
Desktop and the gateway share the `moltis-protocol` guest feature. It uses
`moonkit-machine` for v1 observations, replies and PNG checks. A Mac
must report positive display dimensions and scale, version 1, and both native
permissions for a guest turn. The dimensions in a screenshot reply must match
its PNG header. Moltis decodes strict standard Base64 after checking the encoded
size and pixel count. Watch and the model retain separate payload limits.

The gateway accepts only its existing input operations. Sheprd's command
execution and streaming requests are outside the virtual Mac tool's allowlist.

## Hardware test

With one macOS slot and sufficient memory reserved, use a shut-down Sheprd base image with a writable parent directory on APFS. The temporary clone is created alongside the base, regardless of the working directory or TMPDIR. The test clones only guest disk, auxiliary storage and hardware model. It creates a new machine identifier, reconnects to the running VM, requests shutdown, and explicitly powers off the disposable clone if guest shutdown times out. It measures exclusive file bytes and removes the clone on exit.

```sh
python3 apps/virtual-mac/test_boot.py "$helper" "$base_image_dir"
```

For a clean disposable base with the current restricted agent and both guest
permissions, append `--require-preview`. The smoke checks preview dimensions
and JPEG framing without writing images to disk, takes and returns control,
and verifies that both earlier generations are refused. It exercises the
signed supervisor directly. Test the gateway and Watch separately.

For a disposable base with the v1 guest agent installed and Accessibility already granted inside the VM, append `--require-agent`. This waits up to 90 seconds for the guest agent and sends Escape from each owner through the guest socket. The default smoke covers lifecycle, exclusive lease retention, takeover and stale generation rejection.

### Safari to Preview hardware proof

Use a shut-down, disposable English macOS 26 image with automatic login, Finder active,
Spotlight on Command-Space and Safari configured to ask before downloading. Finish
Safari onboarding first. Leave Downloads empty and Preview as the PDF handler.
The v1 guest agent needs both Screen Recording and Accessibility. This path was
designed for Sheprd's `screencast-base` with its existing agent. Never use an image
with accounts or private files. Guest screenshots are written to the new directory.

```sh
python3 -B apps/virtual-mac/test_boot.py "$helper" "$base_image_dir" \
  --browser-proof "$PWD/guest-proof" --fixture-host 192.168.64.1
```

Set `--fixture-host` to the host address on the VM's NAT bridge. The test serves one
generated PDF at a random path on a temporary port there. It launches Safari through
Spotlight and uses the supervisor's session-bound `agentTool` requests. At Safari's
download prompt it tests rejection of stale agent input, uses the human input path
to approve the fixture, returns control and checks the original grant stays expired.
After a fresh grant it reveals the download in Finder and opens it in Preview.
Apple Vision checks the guest PNGs locally for the active app and a per-run document
number. Each request uses a new helper client. The supervisor, boot and lease must
remain the same. The disposable clone is removed on exit.

This is a scripted hardware test. It does not start a model, gateway or desktop UI.
It uses the macOS tools `xcrun swiftc` and `cupsfilter`. If the guest UI changes,
inspect the saved frames before changing the labels or Safari toolbar offsets.
