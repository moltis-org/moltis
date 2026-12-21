# Moltis for iOS

The [design system](DesignSystem/README.md) pairs reusable SwiftUI components with the settings gallery, navigation rules and accessibility checks.

## DigitalOcean passkeys

After pairing, **Security & Passkey** opens automatically. Tap **Add Passkey** and confirm **Save Passkey** in the iOS authentication sheet. The app uses the generated admin password while it is available. Otherwise, enter the current password in the app. Closing the sheet returns to the same setup step.

New installations serve the bundled `MoltisPasskey.html` at `/ios-passkey.html` on the droplet’s HTTPS origin. The app checks for the `X-Moltis-Passkey: 1` response header before signing in. Only the public WebAuthn request and result pass through the sheet. The password and temporary session cookie stay in the app’s HTTPS client.

Updating the iPhone app alone does not add this page to existing droplets. On older installations, finish setup with the password and add a passkey later in the server’s web security settings.

## Native iOS gateway tests

The following tests use a disposable booted iPhone simulator, the generated Xcode project and cached dependencies. Run them from the iOS branch's repository root. The test host needs the simulator keychain for disposable credentials. The launcher selects local ad hoc signing with no development team and rejects physical destinations. Keep raw results private. Each run creates temporary credentials and deletes its XCTest bundle after inspection.

## Local gateway and restricted grant

```sh
python3 -B scripts/test-ios-sessions.py "$SIMULATOR_UDID"
python3 -B scripts/test-ios-sessions.py "$SIMULATOR_UDID" --identity-save
python3 -B scripts/test-ios-pairing.py "$SIMULATOR_UDID" \
  --relay-checkout "$RELAY_CHECKOUT" --gateway-test "$RELAY_GRANTS" --built-probe "$PAIRED_PROBE"
```

The first command starts an isolated ordinary gateway from `PATH`. It exercises pending approval recovery, actual command output, denial, automatic reconnect and manual retry.

The second pauses the disposable gateway during an identity save, resumes it for a retry and reads back the saved profile.

The third requires the matching `scripts/relay-smoke/paired.py`, `relay_grants` test executable and local Sheprd probe from the relay checkout (introduced in `dc5c35387`). It uses the real gateway router and SQLite on loopback. The host creates the pending approval and observes its decision. The restricted client must receive a forbidden response for `/sh`, retain the draft and document after a policy rejection, restore the same transcript after restart, and lose access on revocation. No model or hosted relay is used. Each run confirms one new grant. The relay fixture's separate two-cycle test covers re-enrollment of the same peer.

## Packaged ordinary operator check

Run from the repository root on macOS with the generated iOS project, cached Xcode dependencies, a local GGUF, `llama-server` and a disposable booted iPhone simulator. Obtain the DMG and mounted daemon SHA-256 values from the packaging handoff. Obtain the executable probe and its SHA-256 from the owner of the matching relay fixture revision. Keep the staged app together so the daemon retains its sibling resources.

The launcher accepts a mounted daemon or a byte-identical staged executable. It verifies the image, compares the nested daemon and checks the probe before starting any service. It reads the Python fixture from the specified Git commit, even if the relay checkout has since advanced.

```sh
artifacts=(
  --dmg "$DMG" --dmg-sha256 "$DMG_SHA256"
  --moltis "$STAGED_DAEMON" --moltis-sha256 "$DAEMON_SHA256"
  --relay-checkout "$RELAY_CHECKOUT" --relay-revision 8d334b39c
  --built-probe "$PROBE" --probe-sha256 "$PROBE_SHA256"
)
python3 -B scripts/test-ios-pairing.py "${artifacts[@]}" --verify-only
python3 -B scripts/test-ios-pairing.py "${artifacts[@]}" "$SIMULATOR_UDID" --model "$MODEL_GGUF" --hosted
```

The first command needs only the artifacts and checkout. The second starts a two-thread model and uses the hosted San Francisco relay. Omit `--hosted` to use the loopback relay. The fixture creates isolated, temporary credentials and owns the encrypted handshake, confirmation controller and tunnel. The native app runs its real GraphQL, upload and chat clients. This check covers the simulator through that bridge. Production scanning, human confirmation and cellular delivery require separate acceptance.

A pass requires the expected XCTest on the requested simulator, fresh ordinary operator credentials, command approval and output, a document turn, local alerts, matching history after restart, live disconnect and rejected access after revocation. Share only the JSON summary. Raw fixture diagnostics and Xcode bundles can include transient credentials or conversation data.

Run the parser and artifact tests with `python3 -B scripts/test_ios_pairing_evidence.py`.

## Host-only close and scope check

Run the production connection policy with the macOS Swift interpreter. The check uses a real WebSocket bound to loopback. It requires no gateway, simulator, account or app signing.

```sh
cat apps/ios/Sources/Networking/RPCTypes.swift scripts/check-ios-socket.swift | swift -
```

An authenticated operator WebSocket closed with code `4003` loses access. The client cancels retries and retires only the matching saved credential. A close before authentication, another code or TCP loss leaves the server eligible for retry. The close reason text alone never revokes a credential.

## Restricted relay sessions

After each authenticated hello, iOS selects the saved private conversation with `sessions.switch`. The relay supplies the selected chat stream automatically. Model changes and session deletion are available only when the hello advertises the corresponding methods.

The composer keeps text and the selected file until the gateway acknowledges a run or queues the turn. A successful RPC can still contain a rejected turn. A lost acknowledgment leaves the draft available for manual recovery. Check the restored transcript before sending it again.

Each document upload gets a fresh storage name. Small PNG, JPEG, GIF, WebP, HEIC and HEIF images can travel inline. Other relay attachments use the document upload path. The client checks the encoded request against the negotiated byte limit before writing to the socket.

For approval testing, have the host create a pending command in the selected session. A scoped request or resolution signal contains only the session key and request ID. The app refreshes the pending list to obtain the command. The older proof-v5 test uses an ordinary key and a slash command. Restricted grants disallow that command, so the older test cannot establish restricted approval delivery.

When reconnecting or reopening a conversation, iOS checks its delivered and pending approval alerts against the current host list. It removes resolved approvals for that conversation and leaves replies and other conversations alone.

## Lock Screen privacy

Live Activities display fixed progress labels and timing. Prompt text, agent names, tool arguments and file names stay out of the ActivityKit payload. Switching sessions, disconnecting from a server or disabling Live Activities dismisses the active turn.

## Native Sheprd enrollment

On iOS 26 or later, tap **Pair an Existing Moltis** to scan a QR invitation with the built-in camera (or paste a `moltis-pair://` link), or open a QR code with Camera. Nearby running Moltis gateways advertising `_moltis._tcp` on the same Wi-Fi also surface automatically in a floating proximity card. The app contacts the hosted San Francisco relay only after **Pair with Mac**. The handshake binds the route, host key and advertised fingerprint. Compare the six digits on both screens before approving on the Mac.

The app checks the complete host identity and exact chat scopes, stores device keys, pinned identity and operator bearer in one device-only Keychain item, then acknowledges the grant. It activates the saved server only after the Mac confirms. If the connection drops during confirmation, revoke any device listed on the Mac before scanning a fresh invitation. The app discards the invitation and does not retain a node token.

Each active paired profile gets a temporary loopback port for the app’s HTTP and WebSocket clients. The listener checks the local request credential before dialing. Encrypted sessions use the pinned host identity and fresh ML-KEM-768 encapsulation. Neither the port nor the credentials belong in UserDefaults. A relay reporting an offline Mac cannot establish whether access was revoked. Delete the saved profile to forget it locally.

### Hosted simulator check

Use a disposable booted simulator on iOS 26 or later and a built daemon with its sibling relay helper. The command sends encrypted test traffic to the hosted relay. The local test controller compares codes and revokes the disposable grant. No Mac administrator key enters the app.

```sh
just ios-generate
python3 -B scripts/relay-smoke/test_host.py "$MOLTIS_BINARY" --hosted --ios \
  xcodebuild -project apps/ios/Moltis.xcodeproj -scheme MoltisGateway \
  -destination "platform=iOS Simulator,id=$SIMULATOR_UDID" \
  -parallel-testing-enabled NO test -only-testing:MoltisGatewayTests/NativeEnrollmentTests
```

This covers native pairing, restoration from Keychain, GraphQL, the chat WebSocket, multi-record document uploads, live revocation and rejected redial. The simulator does not exercise a physical camera or cellular network.

## Offline Demo Mode

Tap **Explore the Demo** on the Connect screen to explore the full iOS UI (Home, Spaces, Routines, Search, Chat with simulated streaming replies, and Account/Persona settings) without connecting to a gateway. Demo Mode runs entirely in memory using sample fixtures (`apps/ios/Sources/Demo/`): it makes zero network requests and never writes to Keychain or `UserDefaults`. Tap **End** or **Connect** in the floating Demo bar (or **Exit Demo Mode** in Settings) to return to the Connect screen.

## TestFlight

`.github/workflows/ios.yml` uploads every change to `main` that touches the iOS app or its GraphQL schema, once the `testflight` GitHub Actions environment holds these secrets:

| Secret | What |
| --- | --- |
| `APPLE_TEAM_ID` | Ten-character Apple Developer team ID |
| `ASC_KEY_ID`, `ASC_ISSUER_ID` | App Store Connect API key with the App Manager role |
| `ASC_KEY_P8` | Contents of the key's `.p8` file |
| `IOS_SIGNING_P12_BASE64`, `IOS_SIGNING_P12_PASSWORD` | Apple Development certificate + private key as base64 `.p12` and its passphrase |

- **Signing:** Xcode signs automatically using the App Store Connect API key. In CI, `apps/ios/tools/signing.sh` imports the stored Apple Development `.p12` into a temporary keychain so Xcode does not create a new certificate on every run; the export re-signs with the team's cloud-managed distribution certificate and uploads directly.
- **Build number:** UTC timestamp `YYYYMMDDHHMM`, or one higher than the highest build App Store Connect already has (`apps/ios/tools/next-build.py`). Override with `BUILD_NUMBER`.
- **What to Test:** Generated from commits touching `apps/ios`, `crates/graphql`, or `crates/schema-export` since the `Source: <sha>` recorded in the previous build's notes (`apps/ios/tools/testflight_notes.py`).
- **External groups:** After processing completes, `apps/ios/tools/testflight_distribution.py` adds the build to every existing external TestFlight group and submits it for Beta App Review.
- **Local upload:** Run `just ios-testflight` (sources `.envrc.local` if present, reads unset `ASC_ISSUER_ID` and `ASC_KEY_P8` from `pass`, and uses the local login keychain for the Apple Development certificate — or falls back to `herdr-gpui/ios-ci-development-p12-*` from `pass` when the login keychain is locked/headless).
- **Tooling tests:** Run `just ios-tools-test`.
