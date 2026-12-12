# Sheprd relay interoperability tests

Run from the Moltis checkout with Python 3.10+, Rust 1.99.0 and a GraphQL-enabled Moltis binary. Supply a clean Sheprd reference checkout at commit `137fec72cbeac8459009d87b2e22e0b7b372b632`. The launcher builds the probe separately with two Cargo jobs because the reference crates require a newer compiler than Moltis. Each run uses a temporary home and fresh test identities.

## Pairing, reconnect and live revocation

```sh
python3 scripts/relay-smoke/run.py \
  --sheprd /path/to/sheprd --pairing-only --moltis /path/to/moltis
```

This mode needs no model. It runs the upstream WebSocket relay on loopback so the test can restart it and check refused dials. It cannot be combined with `--hosted` or `--client`.

1. The fixture encodes and scans a v1 `moltis-pair:` invitation. The scanner accepts only the local test relay. Both the scanner and relay reject an expired one-second invitation.
2. A fresh 120-second invitation starts a Sheprd pairing tunnel. Replay and permanent-key access before approval must fail. The host creates a pending Moltis request using the authenticated tunnel peer as the device ID. The test compares both confirmation codes automatically and checks the full host identity against the invitation.
3. The host approves the request and sends the device token and a separate scoped operator key inside the encrypted tunnel. The node connects to `/ws` and the operator queries `/graphql`. The host admin credential stays in the launcher.
4. The test restarts the gateway with its original data, then restarts the relay. Each time it requires a new node connection ID and the original session in GraphQL. It also opens `/ws/chat` as the operator.
5. The launcher revokes the device token and deletes the associated operator key. The listener removes the device's dial key. Both live sockets must close within five seconds and redial must return `Offline`. Direct checks against the disposable gateway verify that it rejects both credentials independently of the relay.

The test process owns the listener, peer mapping and host identity across restarts. Moltis persists its own device and key records. Production host key storage, coordinated revocation in the daemon and native confirmation screens remain separate work.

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

Chat and simulator mode supply both peers' keys before dialing. Use the separate local pairing mode to exercise enrollment.

## Simulator client

With a test simulator already booted, append `--client` followed by its test command. For example, an Xcode test target can use `--client xcodebuild … test` with the project, scheme, destination and test selector supplied by its owner. Prebuild the test target and use `test-without-building` for suites that take longer than the two-minute client window to compile.

The launcher first verifies the session and chat through a per-run loopback proxy. It then gives the client command `TEST_RUNNER_MOLTIS_TEST_PORT`, `TEST_RUNNER_MOLTIS_TEST_TOKEN` and `TEST_RUNNER_MOLTIS_TEST_SESSION`. XCTest reads these without the `TEST_RUNNER_` prefix. Use the port for both HTTP and WebSocket requests and retain the bearer credential. Each connection opens a separate authenticated Sheprd tunnel. Closing the client command ends the fixture.
