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

The daemon starts `serve` on demand after reserving capacity. Supply an absolute path to a pre-created, user-owned 0700 directory for this guest. Pass the CPU count, RAM in MiB, logical disk capacity in GiB, and optionally a compatible local IPSW. Keep the process independent of the desktop client's standard streams and lifetime.

```sh
moltis-virtual-mac serve "$guest_dir" 4 8192 64 "$ipsw"
```

Use a second process for each operation. The numbers above describe a test allocation. The caller owns admission for host-wide slots and memory, including memory used during install.

| Command | Effect |
| --- | --- |
| `install DIR` | Starts installation from the supplied IPSW. Poll status for progress or failure. A retry replaces the partial installation. |
| `boot DIR` | Opens the installed bundle and starts the VM. |
| `status DIR` | Returns one JSON snapshot, including supervisor ID, current boot ID, phase, installation progress and errors where applicable. |
| `shutdown DIR` | Requests a guest shutdown. A guest may ignore the request or ask for confirmation. |
| `poweroff DIR` | Immediately stops the VM, equivalent to disconnecting power. Unsaved guest work can be lost. Requires an explicit recovery decision. |

The private Unix socket accepts one ASCII command per connection. The client closes its write side and reads one UTF-8 JSON reply to EOF. The supervisor locks the directory for its lifetime. The final `guest/` directory exists after successful installation. A running VM owns its virtio socket and guest display devices. A status reattachment confirms runtime identity. A live display or an input-control lease requires the subsequent session integration.

## Hardware test

With one macOS slot and sufficient memory reserved, run the following on the same APFS volume as a shut-down Sheprd base image. The test clones only guest disk, auxiliary storage and hardware model. It creates a new machine identifier, reconnects to the running VM, requests shutdown, and explicitly powers off the disposable clone if guest shutdown times out. It measures exclusive file bytes and removes the clone on exit.

```sh
python3 apps/virtual-mac/test_boot.py "$TMPDIR/moltis-virtual-mac" "$base_image_dir"
```
