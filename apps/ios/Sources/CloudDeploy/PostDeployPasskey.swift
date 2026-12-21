import Foundation

/// The server verifies the WebAuthn challenge and origin. The nonce binds the
/// system sheet's callback to this specific registration attempt.
struct PostDeployPasskey {
    let url: URL
    private let challengeID: String
    private let state = UUID().uuidString

    static func pageURL(for server: URL) throws -> URL {
        guard server.scheme == "https", server.host != nil, server.user == nil, server.password == nil,
              server.query == nil, server.fragment == nil, server.path.isEmpty || server.path == "/" else {
            throw AuthError.invalidURL
        }
        return server.appendingPathComponent("ios-passkey.html")
    }

    init(server: URL, challenge: [String: Any]) throws {
        let page = try Self.pageURL(for: server)
        guard let identifier = challenge["challenge_id"] as? String, !identifier.isEmpty,
              let options = challenge["options"] as? [String: Any],
              let publicKey = options["publicKey"] as? [String: Any],
              let relyingParty = publicKey["rp"] as? [String: Any],
              let domain = relyingParty["id"] as? String, domain.lowercased() == page.host?.lowercased(),
              var components = URLComponents(url: page, resolvingAgainstBaseURL: false) else {
            throw AuthError.passkeyChallengeInvalid
        }
        challengeID = identifier
        let request = try JSONSerialization.data(withJSONObject: ["state": state, "publicKey": publicKey])
        components.fragment = String(data: request, encoding: .utf8)
        guard let url = components.url else { throw AuthError.invalidURL }
        self.url = url
    }

    func finishBody(callback: URL) throws -> [String: Any] {
        guard let parts = URLComponents(url: callback, resolvingAgainstBaseURL: false),
              parts.scheme == "moltis", parts.host == "passkey", parts.path == "/\(state)",
              parts.user == nil, parts.password == nil, parts.port == nil, parts.query == nil,
              let fragment = parts.fragment,
              let credential = try JSONSerialization.jsonObject(with: Data(fragment.utf8)) as? [String: Any],
              credential["type"] as? String == "public-key",
              let identifier = credential["id"] as? String, !identifier.isEmpty,
              credential["rawId"] as? String == identifier,
              let response = credential["response"] as? [String: String],
              response["clientDataJSON"]?.isEmpty == false, response["attestationObject"]?.isEmpty == false else {
            throw AuthError.passkeyAuthorizationFailed
        }
        return ["challenge_id": challengeID, "name": "Moltis on iPhone", "credential": credential]
    }
}

/// Never forward the admin login body or the registration session to a redirect target.
private final class PasskeySessionDelegate: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest
    ) async -> URLRequest? {
        nil
    }
}

extension PostDeployOnboardingModel {
    func addPasskey(password: String) {
        guard !isBusy, !password.isEmpty else { return }
        errorMessage = nil
        isBusy = true
        passkeyTask = Task {
            defer {
                passkeyTask = nil
                isBusy = false
            }
            guard !Task.isCancelled else { return }
            await registerPasskey(password: password)
        }
    }

    private func registerPasskey(password: String) async {
        let session = URLSession(configuration: .ephemeral, delegate: PasskeySessionDelegate(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        var loggedIn = false
        do {
            let page = try PostDeployPasskey.pageURL(for: server.baseURL)
            var probe = URLRequest(url: page, timeoutInterval: 10)
            probe.httpMethod = "HEAD"
            let (_, response) = try await session.data(for: probe)
            try Task.checkCancellation()
            guard let http = response as? HTTPURLResponse, http.statusCode == 200,
                  http.value(forHTTPHeaderField: "X-Moltis-Passkey") == "1" else {
                errorMessage = "This server doesn’t support in-app passkeys yet. Continue setup with your password."
                return
            }
            try await postAuthJSON(session: session, path: "api/auth/login", body: ["password": password])
            loggedIn = true
            try Task.checkCancellation()
            let challenge = try await postAuthJSON(session: session, path: "api/auth/passkey/register/begin", body: [:])
            let registration = try PostDeployPasskey(server: server.baseURL, challenge: challenge)
            try Task.checkCancellation()
            if let callback = await presentWebSession(url: registration.url, ephemeral: true) {
                try Task.checkCancellation()
                let result = try await postAuthJSON(
                    session: session,
                    path: "api/auth/passkey/register/finish",
                    body: registration.finishBody(callback: callback)
                )
                guard let id = result["id"], !(id is NSNull) else { throw AuthError.passkeyAuthorizationFailed }
                try Task.checkCancellation()
                authStatus.hasPasskey = true
            }
        } catch where Task.isCancelled {
            // Leaving setup cancels registration. Still close an established login below.
        } catch AuthError.serverError(401, _) where !loggedIn {
            bootstrapPassword = nil
            errorMessage = "Could not sign in. Check the current server password."
        } catch {
            errorMessage = "Could not save the passkey. Try again or continue setup without it."
        }
        if loggedIn {
            // A cancelled parent would immediately cancel URLSession's logout request.
            await Task {
                _ = try? await postAuthJSON(session: session, path: "api/auth/logout", body: [:])
            }.value
        }
    }
}
