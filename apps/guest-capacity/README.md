# Host guest admission

This Swift package provides guest admission for a macOS 13 or newer virtual computer supervisor. Ordinary chat skips admission. For a computer request, pass the authenticated session ID, whether it needs macOS and the capabilities it requires. Linux can serve compatible requests while both Mac slots are occupied. The current Linux adapter refuses macOS, browser and input requests.

All participating helpers for the same user open `<moltis data_dir>/guest-capacity` with the same positive headroom setting. Each guest has a stable host-wide ID. Configure CPU count, memory and host headroom explicitly while hardware measurements are pending.

Call `GuestLeaseStore.reserve(_:candidates:sample:)` before installation or boot. Inside the sample closure, obtain the count of **external** running or starting Mac guests, including guests from other apps and users, and call `HostCapacity.read(externalMacGuests:)`. Pass nil if that count is unavailable. Apple Virtualization enforces its own final Mac limit if another app starts concurrently. The shared ledger serializes participating helpers under the same data root.

The memory probe counts free and inactive pages. Admission subtracts host headroom and the full configured allocation of every live lease, including pending boots. This conservative estimate can count resident guest pages twice. When a request must wait, surface the typed `GuestWaitReason` and retry on capacity changes. The caller owns the waiting request and cancellation.

## Disk readiness and admission

For each allocation, estimate the additional physical bytes expected at peak. Use an existing private directory on the target volume, such as the parent of a new guest bundle. Include only remaining restore media writes. For a local IPSW already on disk, use zero. Budget temporary extraction separately, including the system temporary directory if the installer uses it.

```swift
let plan = GuestDiskPlan(destination: root, guestBytes: expectedSparseGrowth,
                         restoreBytes: remainingMediaBytes, stagingBytes: extractionBytes,
                         stagingDirectory: FileManager.default.temporaryDirectory)
let diskReadiness = try store.preflight(plan)
let candidate = GuestCandidate(guestID: root.path, os: .macOS, capabilities: [],
                               memoryBytes: memory, disk: plan)
let lease = try store.reserve(request, candidates: [candidate], sample: sampleHost)
```

Only include `diskReadiness` in a status reply after the supervisor verifies administrator access for that connection. Omit the field for all other callers, including chat channels and tools. Keep the raw wait reason and its associated values on the host.

The administrator's `diskReadiness` describes the limiting filesystem. The `guestBytes`, `restoreBytes` and `stagingBytes` on that filesystem add up to `requiredBytes`. Darwin `fstatfs` supplies `freeBytes` from blocks available to an unprivileged writer. Subtract live `reservedBytes` to obtain `availableBytes`. Staging on the same filesystem shares a single budget. Separate filesystems must each have room. These are filesystem checks, so shared storage pools spanning different filesystem IDs and unrelated writers can still cause allocation failures.

Readiness is advisory. Recreate the operation's plan and pass it to admission before writing files. Under the lease lock, admission samples capacity again and records the full estimate until lease release. This conservative accounting can count writes already reflected in host usage twice. A `disk` wait includes any gap between outstanding reservations and current free space. If multiple eligible guests are blocked on disk, admission reports the smallest measured shortfall on a limiting filesystem. A `diskCapacityUnknown` wait means capacity could not be verified. Missing readiness cannot authorize installation. Verify restore compatibility separately and choose a new growth estimate for an installed guest's next start.

For Linux allocations, provide the expected incremental disk growth as `diskGrowthBytes` to `LinuxSessionGuest` or `LinuxGuest`. A sparse image's logical capacity is independent of its expected physical growth. Existing callers and old leases without a disk plan reserve no disk space. Upgrade every participating writer for complete accounting.

## Linux supervisor handoff

Give each guest its own private writable EFI bundle containing `Disk.img`, `NVRAM` and `MachineIdentifier`. Select the bundle, resource limits and lease store on the host. Treat a client's capabilities as requirements only.

1. Construct `LinuxSessionGuest(bundle:cpuCount:memoryBytes:diskGrowthBytes:)`. In the supervisor's session reservation step, call `reserve(_:using:)` with the session's `GuestRequest` and shared `GuestLeaseStore`.
2. If admission throws `GuestWaitReason`, return `reason.code` as `waitReason` and `reason.message(for: request)` as `requestError`. These defaults omit host capacity and reservation totals. Only a verified administrator may receive `reason.adminMessage(for: request)` for detailed memory and disk diagnostics. Never take the caller's privilege level from the request. Retry a memory or occupancy wait when capacity changes. For `noCompatibleGuest`, select another guest or update the image and its evidence.
3. Retain the lease in the session and pass it to `machine(for:)` on the main actor. Release on preparation failure. The supervisor attaches its delegate and owns startup and shutdown. Keep the lease through client disconnects until the VM stops. The kernel releases it on helper exit. Exclude Linux from running Mac slot markers.

A complete inventory probe saves `tool-inventory.json` alongside the host's bundle files. The adapter checks the disk identity and change time and machine identifier at admission and handoff. Missing, stale or damaged evidence permits only a bare Linux boot with no tool requirements. After a disk write, probe again before claiming tools. Only the allowlisted command-line tools qualify. Rendering a page does not establish guest-agent control.

Run the integration tests on macOS with `swift test --package-path apps/guest-capacity --jobs 1`. These exercise the filesystem lock, process exit, host memory probe and EFI bundle failure path without allocating a guest. A boot smoke test requires a supervisor signed with the Apple virtualization entitlement and a disposable installed EFI image matching the host architecture. [Apple's Linux guest sample](https://developer.apple.com/documentation/virtualization/running-gui-linux-in-a-virtual-machine-on-a-mac)

## Verify an ARM64 Ubuntu cloud image

On Apple silicon, set `BUNDLE` to a disposable EFI bundle containing a writable raw cloud disk, `LEASES` to the shared lease directory, and `PROBE` to a new private output directory. From the repository root, build the ad-hoc signed test program and validate its configuration with the disk attached read-only.

```sh
bash apps/guest-capacity/Smoke/prepare.sh "$BUNDLE" "$LEASES" "$PROBE"
"$PROBE/probe" admit "$BUNDLE" "$LEASES" "$PROBE/seed.iso"
```

The separate `admit` check briefly reserves capacity and releases it on exit. A later boot must pass admission again. This test uses 2 vCPUs, 2 GiB guest RAM, 16 GiB host memory headroom and 8 MiB estimated incremental disk growth for offline inventory. These values apply only to the probe.

On a combined checkout, run `bash apps/guest-capacity/Smoke/test-handoff.sh --compile-only` to compile and link the handoff probe against the Mac supervisor without a guest bundle or capacity reservation.

For a stopped, exclusively available test bundle, exercise the adapter without starting a VM. The second command should exit nonzero with `noCompatibleGuest`. The third requires macOS 14 and a combined checkout containing the Mac supervisor and its version of the lease store. It signs a separate test executable and uses a private test ledger to check that each helper refuses a session held by the other.

```sh
"$PROBE/probe" handoff "$BUNDLE" "$LEASES" test-session
"$PROBE/probe" handoff "$BUNDLE" "$LEASES" test-session browser
bash apps/guest-capacity/Smoke/test-handoff.sh "$BUNDLE" "$PROBE" apps/virtual-mac
```

During an allocated hardware window, run `"$PROBE/probe" boot "$BUNDLE" "$LEASES" "$PROBE/seed.iso"`. Boot writes to the guest disk and EFI store. Use a fresh probe directory for each run so cloud-init sees a new instance ID. The guest reads the NoCloud ISO with networking disabled, reports executable paths and package versions over the serial console, and powers off. The host reports elapsed time, minimum available RAM and its longest sampling interval. A 210-second timeout ends the probe.

For a browser image, supply a trusted ARM64 cloud-init bundle with Chromium or Firefox already installed and usable offline by an unprivileged user. Prepare a fresh seed as above, then use `"$PROBE/probe" boot-browser "$BUNDLE" "$LEASES" "$PROBE/seed.iso"` in an allocated window. The probe installs nothing. It requires a matching executable and either `MOLTIS_DOM` from JavaScript on a local page (Chromium family) or `MOLTIS_SCREENSHOT` from Firefox. A missing or broken launcher fails the check. Verify guest-agent control separately before enabling browser routing.
