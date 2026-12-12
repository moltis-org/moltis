# Native iOS gateway tests

The following tests use a disposable booted iPhone simulator, the generated Xcode project and cached dependencies. Run them from the iOS branch's repository root. The test host needs the simulator keychain for disposable credentials. The launcher selects local ad hoc signing with no development team and rejects physical destinations. Keep raw results private. Each run creates temporary credentials and deletes its XCTest bundle after inspection.

## Local gateway and restricted grant

```sh
python3 -B scripts/test-ios-sessions.py "$SIMULATOR_UDID"
python3 -B scripts/test-ios-pairing.py "$SIMULATOR_UDID" \
  --relay-checkout "$RELAY_CHECKOUT" --gateway-test "$RELAY_GRANTS" --built-probe "$PAIRED_PROBE"
```

The first command starts an isolated ordinary gateway from `PATH`. It exercises pending approval recovery, actual command output, denial, automatic reconnect and manual retry.

The second requires the matching `scripts/relay-smoke/paired.py`, `relay_grants` test executable and local Sheprd probe from the relay checkout (introduced in `dc5c35387`). It uses the real gateway router and SQLite on loopback. The host creates the pending approval and observes its decision. The restricted client must receive a forbidden response for `/sh`, retain the draft and document after a policy rejection, restore the same transcript after restart, and lose access on revocation. No model or hosted relay is used. Each run confirms one new grant. The relay fixture's separate two-cycle test covers re-enrollment of the same peer.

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

## Physical enrollment boundary

The production invitation view validates a preview. It accepts HTTPS relay origins and a single UTC expiry ending in `Z` or `+00:00`. It discards the enrollment secret after decoding. A physical run requires an authenticated mobile transport and desktop listener. The test controller and its loopback endpoint are confined to simulator acceptance. Both hosted and local reports record physical cellular coverage as untested.

After comparing the handshake code and confirming on the host, store the pending node and operator credentials in Keychain before acknowledging the issuance on that same verified stream. The host requires the acknowledgment in less than 120 seconds. Wait for commit before using either credential. On a lost receipt, reconnect to the pinned peer and check the same issuance, host fingerprint, peer X25519 key, compressed dial key and access. The agreed `grantId` is an opaque 32-byte value encoded as unpadded base64url. The initial grant authority at `c291719af` lacks this pre-commit identifier. The follow-up at `116bb2113` implements it for the internal authority and a separate test probe. The Watch proof-v5 fixture cannot deliver it.

A saved profile uses a local UUID and a separate last-session key. Never persist the transient proxy origin. The operator bearer authorizes the chat WebSocket upgrade, GraphQL and document uploads. The authenticated hello must match exactly read and write, plus approvals only when granted. The gateway must also enforce permitted operations on each API and event stream before physical enrollment.
