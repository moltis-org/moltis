# Sheprd relay interoperability tests

Run from the Moltis checkout with Python 3.10+, Rust 1.99.0 and a GraphQL-enabled Moltis binary. Supply a clean Sheprd reference checkout at commit `137fec72cbeac8459009d87b2e22e0b7b372b632`. The launcher builds the probe separately with two Cargo jobs because the reference crates require a newer compiler than Moltis. Each run uses a temporary home and fresh test identities.

To share a build across test clients, replace `--sheprd /path/to/sheprd` with `--built-probe /path/to/moltis-relay-proof`. Use only a trusted executable built from the same sources. The launcher skips Cargo and the checkout revision check in this mode. If a service fails during startup, the launcher reports the path to a private log. It can contain setup codes, so delete it after diagnosis.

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

The test process owns the listener, peer mapping and host identity across restarts. Moltis persists its own device and key records. Production host key storage, coordinated revocation in the daemon and native confirmation screens remain separate work.

### Native confirmation and transcript recovery

On macOS, run the standalone Swift Foundation client from the repository root.

```sh
python3 -B scripts/relay-smoke/run.py --sheprd /path/to/sheprd \
  --pairing-only --confirm-on-client --client swift scripts/relay-smoke/PairedClient.swift
```

To verify a staged daemon through the existing hosted relay, supply the executable from the staged app.

```sh
python3 -B scripts/relay-smoke/run.py --sheprd /path/to/sheprd \
  --moltis "/path/to/Moltis Desktop.app/Contents/MacOS/moltis" \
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
