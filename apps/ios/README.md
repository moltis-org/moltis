# Native iOS packaged gateway check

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

A pass requires the expected XCTest on the requested simulator, fresh enrollment, command approval and output, a document turn, local alerts, matching history after restart, live disconnect and rejected access after revocation. Share only the JSON summary. Raw fixture diagnostics and Xcode bundles can include transient credentials or conversation data.

Run the parser and artifact tests with `python3 -B scripts/test_ios_pairing_evidence.py`.
