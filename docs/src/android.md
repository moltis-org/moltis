# Android sessions

The native client runs on Android 10 and later. Build the debug APK from the repository with Gradle 8.13, JDK 17 or 21, and Android SDK 35.

```sh
gradle -p apps/android assembleDebug
adb install -r apps/android/build/outputs/apk/debug/MoltisAndroid-debug.apk
```

On the Moltis host, create an API key for this device with the scopes `operator.read` and `operator.write`. Include `operator.approvals` if this device should decide execution requests. In the app, enter the gateway's HTTPS origin and the key, then tap **Save and connect**. Android must trust the server certificate. Keys are encrypted with Android Keystore and excluded from backups.

To inspect a `moltis-pair:` invitation, choose **Preview pairing invitation** on **Servers** and paste the invitation into the masked field. The app displays the advertised host fingerprint, relay origins and UTC expiry locally. It clears the input after inspection and closes the preview when the app stops. Treat the invitation as a secret. The advertised fingerprint still needs verification through a live handshake. This build cannot enroll a device from an invitation. Use the HTTPS flow above to connect.

Select a session or tap **New conversation**. The conversation shows the owning server and restores the last open server and session when the app restarts. **Attach file** opens the system document picker. PNG, JPEG, GIF, WebP, HEIC and HEIF images are included in the message. The app reads up to 1 MiB per image. The encoded image, caption and request must also fit the gateway's WebSocket limit (512 KiB by default). If a message is too large or the gateway rejects it, the app keeps the draft and attachment so you can edit them.

Other files use the selected session's upload endpoint with a 25 MiB limit. The app preserves Unicode in display names and replaces path separators and control characters with underscores.

When the gateway sends only the newest part of a conversation, a button above the transcript shows how many earlier messages were omitted, if the count is available. Tap it to load the full history for that session. Android applies replies received during reconnect after the gateway confirms the selected session.

The open conversation receives token deltas over the authenticated `/ws/chat` socket. **Stop** targets that session. When a command requires a decision, the app shows its command text with **Allow once** and **Deny**. Only pending requests for the open session appear.

On the **Sessions** screen, enable **Notify about replies and approvals while connected** for each server you want alerts from. Allow notifications when Android asks. Each server keeps one alert, with no command or message text. Tap it to reopen that server and conversation. Android asks before discarding a draft from another conversation. While connected, the app dismisses an approval alert when another client resolves the request. Replacing a key resets that server's opt-in. The connection closes when the app stops. Previously delivered notifications can still reopen the app. Background push delivery is pending.

After a network interruption or gateway restart, Android reconnects, reopens the saved session and reloads its transcript and pending approvals. If the connection drops during a send, check the recovered history before sending the message again. While connected, Android rechecks the key every 15 seconds on a separate authenticated request. A rejected key clears the saved credential and alerts for that server. Enter a replacement key in **Servers**. Direct access requires a reachable HTTPS gateway. In-app relay enrollment is pending.

## Gateway contract test

Use a local Moltis executable on PATH and set `JAVA_HOME` to the JDK. Pass an Android framework **runtime** jar containing executable `org.json` classes, such as the Android 15 Robolectric framework jar.

```sh
gradle -p apps/android gatewayContract -PandroidRuntimeJar=/path/to/android-all.jar
```

The JVM tests compile the app against the Android SDK. They cover the v1 invitation format, expiry, binding a six-digit comparison to a single invitation, and checking both public identity pins. Credential tests use a disposable AES key to check encryption, tampering and server isolation. The device smoke exercises Android Keystore.

The test starts a disposable loopback gateway with ephemeral credentials. It prepares inline images and documents, checks that Stop receives a response while an upload is blocked, then sends the uploaded document with a turn. It also exercises session isolation, notification routing, reconnect after a daemon restart, recovery and resolution of pending approvals, and key revocation on an active socket. Add `-PlocalModel=/path/to/chat.gguf` with `llama-server` on PATH to verify a nonempty delta and final event for the accepted run, reopen the saved answer, and stop a second live run.

## Paired transport test

Use the [relay smoke fixture](https://github.com/moltis-org/moltis/pull/1374) from a separate checkout and the Sheprd revision pinned there. The fixture supplies a temporary local bridge to a pinned encrypted tunnel, a scoped bearer and a seeded session. It runs on loopback by default. Add `--hosted` before `--client` to exercise the hosted relay.

```sh
python3 "$RELAY_CHECKOUT/scripts/relay-smoke/run.py" --sheprd "$SHEPRD" --model "$LOCAL_GGUF" \
  --client gradle -p "$PWD/apps/android" --offline --max-workers=2 --no-daemon \
  -Dorg.gradle.jvmargs=-Xmx768m -PandroidRuntimeJar="$ANDROID_FRAMEWORK_JAR" -PrelayFixture gatewayContract
```

The JVM runs the app's HTTP and WebSocket clients to list the session, stream another turn and verify its persisted answer on a fresh connection. The fixture owns the pre-enrolled keys and tunnel. Only the test runner accepts its loopback origin. The Android app continues to require HTTPS.

To exercise a fresh grant without a model, use the fixture's confirmation mode. Set `MOLTIS_BIN` to the gateway executable under test.

```sh
python3 "$RELAY_CHECKOUT/scripts/relay-smoke/run.py" --sheprd "$SHEPRD" \
  --pairing-only --confirm-on-client --moltis "$MOLTIS_BIN" \
  --client gradle -p "$PWD/apps/android" --offline --max-workers=2 --no-daemon \
  -Dorg.gradle.jvmargs=-Xmx768m -PandroidRuntimeJar="$ANDROID_FRAMEWORK_JAR" -PrelayFixture gatewayContract
```

The client begins without a gateway address, session or credential. It confirms the six-digit code, checks the host fingerprint, verifies replay rejection and denies a real approval. It uploads a text file and verifies that the original chat socket still responds. The fixture then restarts the gateway and revokes the device while the client checks transcript recovery, connection loss and failed redial. The fixture supplies the encrypted transport and host controls.

## Android device smoke test

Use a disposable Android 15 emulator named `moltis-qa-*` with the English system UI, hardware keyboard enabled, soft keyboard hidden and no existing Moltis installation. Set `ANDROID_SERIAL` to its `emulator-<port>` serial. The test requires `adb`, OpenSSL, a cached Android build toolchain and `moltis` on PATH. Run from the repository root.

```sh
fixture=$(mktemp -d)
python3 apps/android/tests/device_smoke.py "$fixture/test" --prepare gradle
python3 apps/android/tests/device_smoke.py "$fixture/test" --serial "$ANDROID_SERIAL"
```

Preparation builds a temporary copy of the debug app that trusts only the test gateway's short-lived TLS certificate. The regular APK and emulator trust store stay unchanged. The test uses two isolated gateways with the same session key.

The runner enters generated invitations with emulator key events, leaving the clipboard untouched. It checks masking, cancellation, invalid and expired errors, the enrollment warning and the exact public preview. A loopback listener detects attempts to contact the advertised relay. The runner compares app preference hashes, notification permission, API key scopes and pairing records before and after preview. Add `--preview-only` to the `--serial` command to switch servers, verify the original transcript and finish before requesting notification permission.

The test then switches between saved servers, drives the Android permission dialog, rotates the emulator with an unsent draft, restarts the app and gateway, and taps a notification after the app process exits. It checks that the correct transcript opens, that remote denial withdraws the alert and that revoking one credential preserves the other server. The runner uninstalls its app and stops both gateways. Discard the temporary directory, including its test key, and the emulator after testing.
