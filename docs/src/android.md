# Android sessions

The native client runs on Android 10 and later. Build the debug APK from the repository with Gradle 8.13, JDK 17 or 21, and Android SDK 35.

```sh
gradle -p apps/android assembleDebug
adb install -r apps/android/build/outputs/apk/debug/MoltisAndroid-debug.apk
```

On the Moltis host, create an API key for this device with the scopes `operator.read` and `operator.write`. Include `operator.approvals` if this device should decide execution requests. In the app, enter the gateway's HTTPS origin and the key, then tap **Save and connect**. Android must trust the server certificate. Keys are encrypted with Android Keystore and excluded from backups.

Select a session or tap **New conversation**. The conversation shows the owning server and restores the last open server and session when the app restarts. **Attach file** opens the system document picker. PNG, JPEG, GIF and WebP images up to 1 MiB are sent as image content. Other files use the gateway's session upload endpoint with a 25 MiB limit.

The open conversation receives token deltas over the authenticated `/ws/chat` socket. **Stop** targets that session. When a command requires a decision, the app shows its command text with **Allow once** and **Deny**. Only pending requests for the open session appear.

After a network interruption or gateway restart, Android reconnects, reopens the saved session and reloads its transcript and pending approvals. If the connection drops during a send, check the recovered history before sending the message again. After a rejected credential, enter a replacement key in **Servers**. Direct access requires a reachable HTTPS gateway. Relay enrollment and background push delivery are pending.

## Gateway contract test

Use a local Moltis executable on PATH and set `JAVA_HOME` to the JDK. Pass an Android framework **runtime** jar containing executable `org.json` classes, such as the Android 15 Robolectric framework jar.

```sh
gradle -p apps/android gatewayContract -PandroidRuntimeJar=/path/to/android-all.jar
```

The test starts a disposable loopback gateway with ephemeral credentials. It exercises file upload, session isolation, reconnect after a daemon restart, recovery and resolution of pending approvals, and API key revocation. Add `-PlocalModel=/path/to/chat.gguf` with `llama-server` on PATH to verify a nonempty delta and final event for the accepted run against local inference.
