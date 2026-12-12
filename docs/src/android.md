# Android sessions

The native client runs on Android 10 and later. Build the debug APK from the repository with Gradle 8.13, JDK 17 or 21, and Android SDK 35.

```sh
gradle -p apps/android assembleDebug
adb install -r apps/android/build/outputs/apk/debug/MoltisAndroid-debug.apk
```

On the Moltis host, create an API key for this device with the scopes `operator.read` and `operator.write`. In the app, enter the gateway's HTTPS origin and the key, then tap **Save and connect**. Android must trust the server certificate. Keys are encrypted with Android Keystore and excluded from backups.

Select a session or tap **New conversation**. The conversation shows the owning server and restores the last open server and session when the app restarts. **Attach file** opens the system document picker. PNG, JPEG, GIF and WebP images up to 1 MiB are sent as image content. Other files use the gateway's session upload endpoint with a 25 MiB limit.

While the conversation is open, Android refreshes persisted history and retries failed reads. **Stop** targets the displayed session. After a rejected credential, enter a replacement key in **Servers**. This first direct-access version requires a reachable HTTPS gateway. Relay invitations, token streaming, execution approvals and push notifications are pending.

## Gateway contract test

Use a local Moltis executable on PATH and set `JAVA_HOME` to the JDK. Pass an Android framework **runtime** jar containing executable `org.json` classes, such as the Android 15 Robolectric framework jar.

```sh
python3 apps/android/tests/gateway_contract.py --android-runtime /path/to/android-all.jar
```

The test starts a disposable loopback gateway, seeds one transcript, and exercises the Java client against it. The live test uses ephemeral credentials and removes its data on exit.
