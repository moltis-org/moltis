# Export compliance

The app's `Info.plist` declares `ITSAppUsesNonExemptEncryption = false`, so App
Store Connect asks nothing per build. Review this inventory again whenever the
app adds cryptography. This is an inventory, not legal advice.

## What the app encrypts with

Every algorithm comes from Apple's `CryptoKit`, `Security`, and `URLSession`
frameworks, which are part of the operating system:

| Use | Algorithms (OS frameworks) |
| --- | --- |
| HTTPS and WebSockets to Moltis gateways | The system's TLS (`URLSession`) |
| DigitalOcean OAuth PKCE | SHA-256 (`CryptoKit`) |
| Relay pairing and encrypted tunnel (`RelayCrypto`, `RelayPair`, `RelayStream`, `RelayProxy`) | `CryptoKit` X25519 / P-256 key agreement, ML-KEM-768, HKDF-SHA256, ChaChaPoly, SHA-256 |
| Local credentials and server keys | System Keychain (`Security`) |

The app implements no proprietary or custom cryptographic algorithm.
