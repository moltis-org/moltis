# Sheprd relay chat interoperability test

Run this from the Moltis checkout with Python 3.10+, Rust 1.99.0, a GraphQL-enabled Moltis binary, llama-server, and a local chat GGUF. Supply a clean Sheprd reference checkout at commit `137fec72cbeac8459009d87b2e22e0b7b372b632`. The launcher builds the probe separately with two Cargo jobs because the reference crates require a newer compiler than Moltis.

```sh
python3 scripts/relay-smoke/run.py \
  --sheprd /path/to/sheprd \
  --model /path/to/chat.gguf \
  --moltis /path/to/moltis
```

The default starts the upstream WebSocket relay on loopback. Add `--hosted` to use the existing San Francisco relay at `https://sfo3.relay.sheprd.org`. Both paths create fresh relay and tunnel keys, a temporary Moltis home, a scoped API key and a session. The launcher starts a local inference server and removes the temporary state on exit.

The probe opens separate end-to-end encrypted Sheprd sessions for anonymous GraphQL, authenticated GraphQL, and chat. It checks that the anonymous query is denied, the authenticated query returns the seeded session, and the WebSocket reply includes a text delta and final event for the acknowledged run. The gateway runs in behind-proxy mode so a relayed request arriving on loopback still needs its Moltis credentials.

The test supplies both peers' keys before dialing. Device enrollment, revocation, reconnect and physical iOS access have separate acceptance criteria in the v2 roadmap. The probe's host listener runs in the test process.

## Simulator client

With a test simulator already booted, append `--client` followed by its test command. For example, an Xcode test target can use `--client xcodebuild … test` with the project, scheme, destination and test selector supplied by its owner. Prebuild the test target and use `test-without-building` for suites that take longer than the two-minute client window to compile.

The launcher first verifies the session and chat through a per-run loopback proxy. It then gives the client command `TEST_RUNNER_MOLTIS_TEST_PORT`, `TEST_RUNNER_MOLTIS_TEST_TOKEN` and `TEST_RUNNER_MOLTIS_TEST_SESSION`. XCTest reads these without the `TEST_RUNNER_` prefix. Use the port for both HTTP and WebSocket requests and retain the bearer credential. Each connection opens a separate authenticated Sheprd tunnel. Closing the client command ends the fixture.
