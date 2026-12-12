# Host guest admission

This Swift package provides guest admission for a macOS 13 or newer virtual computer supervisor. For ordinary chat, skip guest admission. For a computer request, pass the session ID, whether it needs macOS, the capabilities it requires, and a preference-ordered list of installed guests. Verify capabilities against the image and its guest agent before offering it. A Linux image with a browser can serve a browser-only task while both Mac slots are occupied.

All participating helpers for the same user open `<moltis data_dir>/guest-capacity` with the same positive headroom setting. Each guest has a stable host-wide ID. For Linux, use the candidate provided by `LinuxGuest`. Configure CPU count, memory and host headroom explicitly while hardware measurements are pending.

Call `GuestLeaseStore.reserve(_:candidates:sample:)` before installation or boot. Inside the sample closure, obtain the count of **external** running or starting Mac guests, including guests from other apps and users, and call `HostCapacity.read(externalMacGuests:)`. Pass nil if that count is unavailable. Apple Virtualization enforces its own final Mac limit if another app starts concurrently. The shared ledger serializes participating helpers under the same data root.

The memory probe counts free and inactive pages. Admission subtracts host headroom and the full configured allocation of every live lease, including pending boots. This conservative estimate can count resident guest pages twice. When a request must wait, surface the typed `GuestWaitReason` and retry on capacity changes. The caller owns the waiting request and cancellation.

For an admitted Linux guest, pass the returned lease to `LinuxGuest.machine(for:)`. For a single named Linux guest, `prepare(_:using:)` combines reservation and preparation. Supply a separate writable EFI bundle for each guest containing `Disk.img`, `NVRAM` and `MachineIdentifier` from the installation. The supervisor owns the returned VZ machine, attaches its delegate, starts the VM and retains the lease until installation or execution actually stops. The kernel releases the lease on helper exit. A desktop client disconnect leaves the helper's lease intact.

Run the integration tests on macOS with `swift test --package-path apps/guest-capacity --jobs 2`. These exercise the filesystem lock, process exit, host memory probe and EFI bundle failure path without allocating a guest. A boot smoke test requires a supervisor signed with the Apple virtualization entitlement and a disposable installed EFI image matching the host architecture. [Apple's Linux guest sample](https://developer.apple.com/documentation/virtualization/running-gui-linux-in-a-virtual-machine-on-a-mac)

## Verify an ARM64 Ubuntu cloud image

On Apple silicon, set `BUNDLE` to a disposable EFI bundle containing a writable raw cloud disk, `LEASES` to the shared lease directory, and `PROBE` to a new private output directory. From the repository root, build the ad-hoc signed test program and validate its configuration with the disk attached read-only.

```sh
bash apps/guest-capacity/Smoke/prepare.sh "$BUNDLE" "$LEASES" "$PROBE"
"$PROBE/probe" admit "$BUNDLE" "$LEASES" "$PROBE/seed.iso"
```

The separate `admit` check briefly reserves capacity and releases it on exit. A later boot must pass admission again. This test uses 2 vCPUs, 2 GiB guest RAM and 16 GiB host headroom. These values apply only to the probe.

During an allocated hardware window, run `"$PROBE/probe" boot "$BUNDLE" "$LEASES" "$PROBE/seed.iso"`. Boot writes to the guest disk and EFI store. Use a fresh probe directory for each run so cloud-init sees a new instance ID. The guest reads the NoCloud ISO with networking disabled, reports executable paths and package versions over the serial console, and powers off. The host reports elapsed time, minimum available RAM and its longest sampling interval. A 210-second timeout ends the probe.

`MOLTIS_DOM` records a Chromium-family browser executing JavaScript on a local page. `MOLTIS_SCREENSHOT` records a successful Firefox screenshot. An installed launcher alone qualifies for neither result. Verify guest-agent control separately before routing a session to the browser.
