# Sheprd relay interoperability tests

Run from the Moltis checkout with Python 3.10+, Rust 1.99.0 and a GraphQL-enabled Moltis binary. Supply a clean Sheprd reference checkout at commit `137fec72cbeac8459009d87b2e22e0b7b372b632`. The launcher builds the probe separately with two Cargo jobs because the reference crates require a newer compiler than Moltis. Each run uses a temporary home and fresh test identities.

To share a build across test clients, replace `--sheprd /path/to/sheprd` with `--built-probe /path/to/moltis-relay-proof`. Use only a trusted executable built from the same sources. The launcher skips Cargo and the checkout revision check in this mode. If a service fails during startup, the launcher reports the path to a private log. It can contain setup codes, so delete it after diagnosis.

## Daemon-hosted pairing

The experimental Unix transport uses the same pinned upstream crates and
lockfile as the probe. The daemon only starts the sibling `moltis-relay`
executable for a local administrator's pairing request or to restore a previous
host identity. See [packaging](../../docs/src/desktop-app.md#building-with-sheprd-relay).
Use a trusted binary directory. Only install the host built by `build_host.py`.
Never install a test peer or proof executable as the host.

Run the daemon integration test on macOS with Python 3.12+, Rust 1.99.0 and a
portable gateway built from this checkout.

```sh
python3 -B scripts/relay-smoke/test_host.py target/debug/moltis --checkout "$SHEPRD_CHECKOUT"
```

The test starts a real loopback relay and a disposable gateway. It cancels the
first QR, compares the second invitation's code with the tunnel transcript,
rejects a stale approval, exchanges the device's permanent dial key and grant,
then checks anonymous and admin denials, scoped GraphQL, restart recovery,
the chat WebSocket, an attachment over 2 MiB, revocation and redial. No hosted traffic or model is needed.
The test binary substitutes a loopback endpoint for the public endpoint in the
invitation. Only the test coordinator handles the admin credential.

Add `--hosted` to exercise the packaged daemon and its actual sibling
`moltis-relay` through the San Francisco service. This sends encrypted test
traffic with fresh keys and a temporary profile. The default stays on loopback.

The client sends its compressed P-256 dial key inside the encrypted handshake
before waiting for host approval. After confirmation the host sends its full
identity and a length-prefixed JSON grant. The client echoes the 43-byte grant
ID and waits for the same receipt before reconnecting. Each new encrypted
stream carries HTTP with the granted operator bearer, including WebSocket
upgrades. The dedicated listener accepts only this grant. It has no node or
administrative endpoints.

## Pairing, reconnect and live revocation

```sh
python3 scripts/relay-smoke/run.py \
  --sheprd /path/to/sheprd --pairing-only --moltis /path/to/moltis
```

This mode needs no model. The default runs the upstream WebSocket relay on loopback. Add `--hosted` before `--client` to use the San Francisco relay over WSS. Hosted mode only restarts the disposable Moltis gateway. The one-second expiry probe, pre-approval dial and relay restart run exclusively on loopback.

1. The fixture encodes and scans a v1 `moltis-pair:` invitation. The scanner requires the selected test relay. On loopback both the scanner and relay reject an expired one-second invitation.
2. A fresh 120-second invitation starts a Sheprd pairing tunnel. Replay and permanent-key access before approval must fail. The host creates a pending Moltis request using the authenticated tunnel peer as the device ID. The test compares both confirmation codes automatically and checks the full host identity against the invitation.
3. The host approves the request and sends the device token and a separate scoped operator key inside the encrypted tunnel. The node connects to `/ws` and the operator queries `/graphql`. The host admin credential stays in the launcher.
4. The test restarts the local relay when applicable, then restarts the gateway with its original data. Each time it requires a new node connection ID and the original session in GraphQL. It also opens `/ws/chat` as the operator.
5. The launcher revokes the device token and deletes the associated operator key. The listener removes the device's dial key. Both live sockets must close within five seconds and redial must return `Offline`. Direct checks against the disposable gateway verify that it rejects both credentials independently of the relay.

The launcher above owns the listener, peer mapping and host identity across restarts. It exercises the existing node and API key endpoints. To test the daemon's grant authority, use the separate mode below.

### Daemon grant permissions

The lower-level daemon tests below activate temporary grants directly through the internal authority. The earlier launcher flows use ordinary API keys and do not demonstrate the daemon permission boundary.

The router classifies an operator by its verified API key row and a node by its verified device token. An unrelated operator with identical scope names keeps the ordinary gateway policy. A relay node authenticates only for lifecycle checks. It cannot register commands, invoke methods or receive broadcasts.

| Transport | Granted access |
| --- | --- |
| HTTP RPC | `health` and a private `sessions.list`, with empty parameters |
| GraphQL POST | Session list, search of key, label or preview, and model list. The restricted schema has no mutations, subscriptions or administrative resolvers. |
| WebSocket | `sessions.switch` then `chat.history`, `chat.peek`, `chat.abort` and `chat.send` on the selected eligible session. No custom subscriptions or client replies to server RPC. |
| Events | Selected chat text and status only. The approvals mode also receives scoped request IDs and refreshes its pending list. |
| Documents | POST to the selected session's upload path with a new storage filename. A turn may reference one of the latest 32 uploads for that grant and current selection. Switching sessions or reconnecting requires a new upload. |
| Approvals | Only ChatAndApprovals may request the selected session's pending commands and resolve one of its live IDs. No global approvals or client-supplied commands. |

Eligible sessions are private `main`, UUID or `session:` chats without channel, project, node, external agent or parent bindings. New sessions use `main`, a UUID, or `session:` followed by a UUID. Turns allow text, supported base64 image blocks and one document. They reject slash commands and use public context with all tools denied. The transcript omits tool messages and raw attachment contents.

The outer `chat.send` response confirms RPC delivery. Inspect the inner payload before clearing a draft. Accepted turns carry `{"ok":true,"runId":"…"}` or `{"ok":true,"queued":true,"mode":"…"}`. A policy block returns outer `ok:true` and payload `{"ok":false,"rejected":true,"reason":"Message rejected"}`. The host keeps the hook's reason private. Unknown receipts and service errors return `UNAVAILABLE`.

Treat `exec.approval.requested` and `exec.approval.resolved` as refresh signals. Each payload contains only `sessionKey` and `requestId`. Query `exec.approval.request` again for the selected session, including after reconnecting. A resolution can originate from a different client.

The permissions test runs the real router, session service, approval manager and chat service. An empty registry exercises `UNAVAILABLE`, malformed turns exercise `FORBIDDEN`, and a blocking hook rejects a turn after model selection without contacting the loopback model endpoint. The confirmed-peer test below additionally checks HTTP liveness and denied channel and node operations through encrypted streams.

### Native client against a scoped grant

On macOS, build the current probe as below and compile the HTTPD integration test with GraphQL. Run the executable from Cargo's output with this driver. Both binary paths must point to trusted builds from this revision.

```sh
cargo test -p moltis-httpd --features graphql --test relay_grants --no-run
python3 -B scripts/relay-smoke/paired.py --gateway-test "$RELAY_GRANTS" \
    --probe "$PROBE" --client swift scripts/relay-smoke/PairedClient.swift
```

The driver always runs locally. It starts the real gateway router in the test executable, with a fresh directory, SQLite database and seeded private conversation. The probe carries the confirmed peer and receipt through the encrypted pairing stream. A private Unix socket connects the test host to the driver. The native client receives only the disposable control environment below with `RELAY=scoped`. No host API key, external inference or hosted relay is needed.

Use the same authenticated POST sequence as the client-confirmed fixture, with two additional empty requests between `/confirm` and `/restart`. The first, `/approval`, returns 204 after the host creates and broadcasts a session-bound request labeled `Review test attachment`. Resolve that request over the paired WebSocket. The second, `/approved`, returns 204 only after the approval manager receives the approval. No command runs. A real message hook then blocks sends so clients can check draft retention. Restart discards the entire gateway runtime and reopens the saved session and grant. Revocation checks the live node close before dropping the dial key and independently checks both credentials at the gateway. The two-cycle test below covers fresh enrollment on the same database.

### Confirmed peer against the daemon grant authority

Build the probe from this revision. The earlier Watch proof-v5 binary lacks the encrypted receipt exchange. The grant test uses only a local Sheprd relay, private subprocess pipes and the gateway's existing WebSocket routes. Use an absolute path to a trusted executable.

```sh
export SHEPRD_CHECKOUT=/path/to/sheprd
build=$(mktemp -d)
export MOLTIS_TEST_RELAY_PROBE="$build/target/release/moltis-relay-proof"
python3 -B - "$build" <<'PY'
import os, pathlib, sys
sys.path.insert(0, "scripts/relay-smoke")
from run import build_probe
build_probe(pathlib.Path(os.environ["SHEPRD_CHECKOUT"]), pathlib.Path(sys.argv[1]))
PY
cargo test -j2 -p moltis-httpd --test relay_grants -- --nocapture
```

Look for `Confirmed Sheprd grant ACK` in the test output. Without the environment variable, the standard gateway tests still cover restart, interrupted writes, credential reset and migration from the pre-grant schema.

The probe sends the verified host fingerprint, remote X25519 key and compressed dial key to the test process. After confirmation the client receives both pending secrets and acknowledges the grant ID inside the pairing stream. The daemon rejects an independent host and a mismatched receipt. The test reopens SQLite, replaces the gateway server, restores only the enrolled peer, then uses the mobile proxy with both clients' protocol-v4 connect shapes. The node and both operators must receive authenticated close code 4003 before the listener withdraws the dial key. The second round reuses the client identity with a fresh invitation, dial key and grant ID.

These operator requests exercise the protocol used by the native apps. Native UI, secure credential storage and the production listener require separate acceptance runs.

### Native confirmation and transcript recovery

On macOS, run the standalone Swift Foundation client from the repository root.

```sh
python3 -B scripts/relay-smoke/run.py --sheprd /path/to/sheprd \
  --pairing-only --confirm-on-client --client swift scripts/relay-smoke/PairedClient.swift
```

To verify a staged daemon through the existing hosted relay, supply the executable from the staged app.

```sh
python3 -B scripts/relay-smoke/run.py --sheprd /path/to/sheprd \
  --moltis "/path/to/Moltis.app/Contents/MacOS/moltis" \
  --hosted --pairing-only --confirm-on-client --client swift scripts/relay-smoke/PairedClient.swift
```

The fixture submits and denies a disposable `printf` request through Moltis to persist a real turn without executing it. The client starts with no gateway credential. It confirms the pairing code, compares the returned host fingerprint with the invitation, and selects the session over an authenticated WebSocket. It checks that a gateway restart closes the socket and produces a new connection ID with identical history, including the original run ID. It then asks the host to revoke the device while the new socket is open and verifies closure and refusal of another connection.

The local relay uses the upstream default of four sessions per dial key. One carries the node connection. The proxy queues excess requests while the native client uses the other three. On loopback the Swift client runs an upload and three GraphQL queries concurrently, then verifies the same chat socket still returns the original transcript. Hosted runs omit this concurrency test.

For other clients, replace the command after `--client`. The launcher sets environment variables with prefix `TEST_RUNNER_MOLTIS_TEST_`. XCTest removes `TEST_RUNNER_`. Keep these values out of logs. The test-only control server listens on `127.0.0.1` at `CONTROL_PORT`. Send `Authorization: Bearer <CONTROL_TOKEN>` only to this server.

| Step | Caller contract |
| --- | --- |
| Confirm | With `--confirm-on-client`, POST the six ASCII digits from `PAIRING_CODE` to `/confirm` as the raw body. Expect HTTP 200 with JSON fields `port`, `token`, `session` and `hostFingerprint`. Compare the last field to `HOST_FINGERPRINT` before connecting. The test operator has read, write and approval scopes. |
| Connect | Use the returned port on loopback for GraphQL and `/ws/chat`. Authenticate with the returned token. Without `--confirm-on-client`, the launcher confirms automatically and passes `PORT`, `TOKEN` and `SESSION` with read and write scopes. |
| Restart | POST an empty body to `/restart` with a live connection. HTTP 204 means the gateway is ready again. Reconnect using the same port, credential and session. |
| Revoke | POST an empty body to `/revoke` while reconnected. HTTP 204 follows credential revocation and relay removal. Check socket loss and refused redial before exiting successfully. |

The control server rejects requests out of order. A wrong six-digit code rejects the pending Moltis enrollment. The proxy opens an encrypted session per connection using the newly confirmed keys. For a client test that also needs inference, pass `--model-port PORT` before `--client` with a separate local test llama-server already serving the alias `relay-proof`.

## Streamed chat

Chat requires llama-server and a local chat GGUF.

```sh
python3 scripts/relay-smoke/run.py \
  --sheprd /path/to/sheprd \
  --model /path/to/chat.gguf \
  --moltis /path/to/moltis
```

The default starts the upstream WebSocket relay on loopback. Add `--hosted` to use the existing San Francisco relay at `https://sfo3.relay.sheprd.org`. Both paths create fresh relay and tunnel keys, a temporary Moltis home, a scoped API key and a session. The launcher starts a local inference server and removes the temporary state on exit.

The probe opens separate end-to-end encrypted Sheprd sessions for anonymous GraphQL, authenticated GraphQL, and chat. It checks that the anonymous query is denied, the authenticated query returns the seeded session, and the WebSocket reply includes a text delta and final event for the acknowledged run. The gateway runs in behind-proxy mode so a relayed request arriving on loopback still needs its Moltis credentials.

The `--model` path supplies both peers' keys before dialing. Use the separate local pairing mode to exercise enrollment.

### Pre-enrolled simulator client

With a test simulator already booted, append `--client` followed by its test command. For example, an Xcode test target can use `--client xcodebuild … test` with the project, scheme, destination and test selector supplied by its owner. Prebuild the test target and use `test-without-building` for suites that take longer than the two-minute client window to compile.

The launcher first verifies the session and chat through a per-run loopback proxy. It then gives the client command `TEST_RUNNER_MOLTIS_TEST_PORT`, `TEST_RUNNER_MOLTIS_TEST_TOKEN` and `TEST_RUNNER_MOLTIS_TEST_SESSION`. XCTest reads these without the `TEST_RUNNER_` prefix. Use the port for both HTTP and WebSocket requests and retain the bearer credential. Each connection opens a separate authenticated Sheprd tunnel. Closing the client command ends the fixture.
