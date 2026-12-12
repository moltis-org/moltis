# Virtual Mac supervisor

On Apple silicon, `moltis-virtual-mac` owns one Virtualization.framework machine. Desktop and daemon clients can exit independently. The guest and IPC endpoint live for the lifetime of the supervisor process. This executable is the local backend for the desktop integration under development.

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
| `install DIR` | Starts installation from the supplied IPSW. Poll status for progress or failure. A retry replaces the partial installation. |
| `cancelInstall DIR` | Requests cancellation through the active Apple installer. The lease is held until its completion handler fires. |
| `boot DIR` | Opens the installed bundle and starts the VM. |
| `status DIR` | Returns one JSON snapshot, including supervisor ID, current boot ID, phase, installation progress and errors where applicable. |
| `shutdown DIR` | Requests a guest shutdown. A guest may ignore the request or ask for confirmation. |
| `poweroff DIR` | Immediately stops the VM, equivalent to disconnecting power. Unsaved guest work can be lost. Requires an explicit recovery decision. |

Standalone CLI clients can send a command name. Daemon-managed helpers accept a session-bound JSON command over the private Unix socket. The client closes its write side and reads one UTF-8 JSON reply to EOF. The supervisor locks the directory for its lifetime. The final `guest/` directory exists after successful installation. A running VM owns its virtio socket and guest display devices. A status reattachment confirms runtime identity. The active lease and control generation survive client disconnects. During takeover the command loop waits for the preceding guest action to finish, then advances the generation. Old queued input is refused after handback. If a sent input loses its acknowledgement, the supervisor requires a guest restart before allowing further input or transfer.

## Gateway session RPC

An authenticated operator with admin scope selects a session with `sessions.switch`. Each `guest.*` request derives its session from that connection. The daemon resolves its sibling `moltis-virtual-mac`, checks its signature and virtualization entitlement, and stores this session's bundle under `<data_dir>/virtual-mac/<SHA256(session key)>/guest`. A local compatible restore image may be pre-staged at `<data_dir>/virtual-mac/restore.ipsw`. Installation is a separate explicit request. The alpha launch profile reserves four CPUs and 8 GiB RAM, with a 64 GiB logical disk.

- `guest.status`, `guest.install`, `guest.cancelInstall`, `guest.boot`, `guest.shutdown`, and `guest.poweroff` return lifecycle state. A refusal can include `requestError` and `waitReason`.
- `guest.takeControl` and `guest.returnControl` take the current `generation` UUID and return the new owner and generation.
- `guest.observe` takes `{"input":{"op":"hello"}}` or `{"input":{"op":"screenshot"}}`. The guest-side v1 agent listens on virtio port 7470. It needs guest Accessibility permission for input and Screen Recording permission for screenshots.
- `guest.humanInput` and `guest.agentInput` accept the owner's current generation and an `input` object with a `click`, `key`, or `type` operation. Send text in batches of up to 512 characters. Example payload: `{"generation":"<uuid>","input":{"op":"type","text":"hello"}}`. The host sends only to the selected VM's virtio socket. An unreachable guest agent returns an error.

## Hardware test

With one macOS slot and sufficient memory reserved, run the following on the same APFS volume as a shut-down Sheprd base image. The test clones only guest disk, auxiliary storage and hardware model. It creates a new machine identifier, reconnects to the running VM, requests shutdown, and explicitly powers off the disposable clone if guest shutdown times out. It measures exclusive file bytes and removes the clone on exit.

```sh
python3 apps/virtual-mac/test_boot.py "$helper" "$base_image_dir"
```

For a disposable base with the v1 guest agent installed and Accessibility already granted inside the VM, append `--require-agent`. This waits up to 90 seconds for the guest agent and sends Escape from each owner through the guest socket. The default smoke covers lifecycle, exclusive lease retention, takeover and stale generation rejection.
