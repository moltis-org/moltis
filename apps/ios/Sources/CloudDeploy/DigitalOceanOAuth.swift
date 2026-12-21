import CryptoKit
import Foundation
import Security

/// DigitalOcean OAuth 2.0 public-client tokens obtained via Dynamic Client
/// Registration (RFC 7591) + PKCE (S256).
struct DigitalOceanOAuthTokens: Codable, Equatable, Sendable {
    var clientID: String
    var accessToken: String
    var refreshToken: String?
    var expiresAtUnix: UInt64?

    init(
        clientID: String,
        accessToken: String,
        refreshToken: String? = nil,
        expiresAtUnix: UInt64? = nil
    ) {
        self.clientID = clientID
        self.accessToken = accessToken
        self.refreshToken = refreshToken
        self.expiresAtUnix = expiresAtUnix
    }

    func isExpiring(nowUnix: UInt64 = UInt64(Date().timeIntervalSince1970)) -> Bool {
        guard let exp = expiresAtUnix else { return false }
        return nowUnix + 300 >= exp
    }
}

/// Stored DigitalOcean credential in Keychain (OAuth preferred, PAT fallback).
enum DigitalOceanStoredAuth: Codable, Equatable, Sendable {
    case oauth(DigitalOceanOAuthTokens)
    case personalToken(String)

    var bearer: String {
        switch self {
        case let .oauth(tokens): tokens.accessToken
        case let .personalToken(token): token
        }
    }

    var isOAuth: Bool {
        if case .oauth = self { return true }
        return false
    }

    /// Parses either JSON-encoded `DigitalOceanStoredAuth` or a raw PAT string.
    static func decodeStored(_ raw: String) -> DigitalOceanStoredAuth? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed.hasPrefix("{"),
           let data = trimmed.data(using: .utf8),
           let decoded = try? JSONDecoder().decode(DigitalOceanStoredAuth.self, from: data) {
            return decoded
        }
        return .personalToken(trimmed)
    }

    func encodeStored() -> String? {
        guard let data = try? JSONEncoder().encode(self) else { return nil }
        return String(data: data, encoding: .utf8)
    }
}

struct DigitalOceanOAuthRequest: Equatable, Sendable {
    let clientID: String
    let redirectURI: String
    let state: String
    let codeVerifier: String
    let authorizeURL: URL
}

enum DigitalOceanOAuthError: LocalizedError, Equatable, Sendable {
    case invalidResponse(String)
    case providerError(status: Int, message: String)

    var errorDescription: String? {
        switch self {
        case let .invalidResponse(message): message
        case let .providerError(status, message): "DigitalOcean OAuth error (\(status)): \(message)"
        }
    }
}

/// DigitalOcean OAuth 2.0 public-client flow using RFC 7591 Dynamic Client
/// Registration and RFC 7636 PKCE (S256).
struct DigitalOceanOAuth: Sendable {
    static let defaultBaseURL = "https://cloud.digitalocean.com"
    static let mobileCallbackScheme = "moltis"
    static let mobileRedirectURI = "moltis://oauth/digitalocean"
    static let scope = "read write"

    private let baseURL: String
    private let session: URLSession

    init(baseURL: String = Self.defaultBaseURL, session: URLSession = .shared) {
        self.baseURL = baseURL.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        self.session = session
    }

    /// Generates an RFC 7636 S256 PKCE code challenge from `verifier`.
    static func pkceChallenge(verifier: String) -> String {
        let digest = SHA256.hash(data: Data(verifier.utf8))
        return base64URL(Data(digest))
    }

    static func randomURLSafe(byteCount: Int) -> String {
        var bytes = [UInt8](repeating: 0, count: byteCount)
        _ = SecRandomCopyBytes(kSecRandomDefault, byteCount, &bytes)
        return base64URL(Data(bytes))
    }

    static func base64URL(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    /// Registers a public PKCE client via DigitalOcean RFC 7591 registration.
    func registerPublicClient(redirectURI: String = Self.mobileRedirectURI) async throws -> String {
        guard let url = URL(string: "\(baseURL)/v1/oauth/register") else {
            throw DigitalOceanOAuthError.invalidResponse("Invalid DigitalOcean OAuth URL")
        }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Moltis/1", forHTTPHeaderField: "User-Agent")
        let payload: [String: Any] = [
            "client_name": "Moltis",
            "redirect_uris": [redirectURI],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        ]
        request.httpBody = try JSONSerialization.data(withJSONObject: payload)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw DigitalOceanOAuthError.invalidResponse("Non-HTTP OAuth registration response")
        }
        guard (200..<300).contains(http.statusCode) else {
            let message = Self.extractError(data, status: http.statusCode)
            throw DigitalOceanOAuthError.providerError(status: http.statusCode, message: message)
        }
        let decoded = try JSONDecoder().decode(OAuthRegisterResponse.self, from: data)
        guard !decoded.clientId.isEmpty else {
            throw DigitalOceanOAuthError.invalidResponse("DigitalOcean OAuth registration omitted client_id")
        }
        return decoded.clientId
    }

    /// Builds a complete PKCE authorization request for `ASWebAuthenticationSession`.
    func beginAuthorization(redirectURI: String = Self.mobileRedirectURI) async throws -> DigitalOceanOAuthRequest {
        let clientID = try await registerPublicClient(redirectURI: redirectURI)
        let state = Self.randomURLSafe(byteCount: 16)
        let verifier = Self.randomURLSafe(byteCount: 32)
        let challenge = Self.pkceChallenge(verifier: verifier)
        let url = try buildAuthorizeURL(
            clientID: clientID,
            redirectURI: redirectURI,
            state: state,
            challenge: challenge
        )
        return DigitalOceanOAuthRequest(
            clientID: clientID,
            redirectURI: redirectURI,
            state: state,
            codeVerifier: verifier,
            authorizeURL: url
        )
    }

    func buildAuthorizeURL(
        clientID: String,
        redirectURI: String,
        state: String,
        challenge: String
    ) throws -> URL {
        guard var components = URLComponents(string: "\(baseURL)/v1/oauth/authorize") else {
            throw DigitalOceanOAuthError.invalidResponse("Invalid authorize URL")
        }
        components.queryItems = [
            URLQueryItem(name: "response_type", value: "code"),
            URLQueryItem(name: "client_id", value: clientID),
            URLQueryItem(name: "redirect_uri", value: redirectURI),
            URLQueryItem(name: "scope", value: Self.scope),
            URLQueryItem(name: "state", value: state),
            URLQueryItem(name: "code_challenge", value: challenge),
            URLQueryItem(name: "code_challenge_method", value: "S256")
        ]
        guard let url = components.url else {
            throw DigitalOceanOAuthError.invalidResponse("Could not assemble DigitalOcean authorize URL")
        }
        return url
    }

    /// Validates callback `state` and extracts the authorization `code`.
    static func parseCallback(url: URL, expectedState: String) throws -> String {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let pairs = items.compactMap { item in item.value.map { (item.name, $0) } }
        let map = Dictionary(pairs, uniquingKeysWith: { _, latest in latest })
        guard map["state"] == expectedState else {
            throw DigitalOceanOAuthError.invalidResponse("DigitalOcean sign-in state mismatch. Please try again.")
        }
        if let err = map["error"] {
            throw DigitalOceanOAuthError.providerError(status: 400, message: map["error_description"] ?? err)
        }
        guard let code = map["code"], !code.isEmpty else {
            throw DigitalOceanOAuthError.invalidResponse("DigitalOcean did not return an authorization code.")
        }
        return code
    }

    /// Exchanges an authorization code + PKCE verifier for access and refresh tokens.
    func exchangeCode(request auth: DigitalOceanOAuthRequest, code: String) async throws -> DigitalOceanOAuthTokens {
        try await postTokenForm(clientID: auth.clientID, params: [
            ("grant_type", "authorization_code"),
            ("client_id", auth.clientID),
            ("code", code),
            ("redirect_uri", auth.redirectURI),
            ("code_verifier", auth.codeVerifier)
        ])
    }

    /// Refreshes an expired access token using the stored refresh token.
    func refresh(clientID: String, refreshToken: String) async throws -> DigitalOceanOAuthTokens {
        try await postTokenForm(clientID: clientID, params: [
            ("grant_type", "refresh_token"),
            ("client_id", clientID),
            ("refresh_token", refreshToken)
        ])
    }

    /// Best-effort revocation when signing out.
    func revoke(token: String) async {
        guard let url = URL(string: "\(baseURL)/v1/oauth/revoke") else { return }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.httpBody = Self.formEncode([("token", token)]).data(using: .utf8)
        _ = try? await session.data(for: request)
    }

    private func postTokenForm(clientID: String, params: [(String, String)]) async throws -> DigitalOceanOAuthTokens {
        guard let url = URL(string: "\(baseURL)/v1/oauth/token") else {
            throw DigitalOceanOAuthError.invalidResponse("Invalid token URL")
        }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Moltis/1", forHTTPHeaderField: "User-Agent")
        request.httpBody = Self.formEncode(params).data(using: .utf8)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw DigitalOceanOAuthError.invalidResponse("Non-HTTP token response")
        }
        guard (200..<300).contains(http.statusCode) else {
            let message = Self.extractError(data, status: http.statusCode)
            throw DigitalOceanOAuthError.providerError(status: http.statusCode, message: message)
        }
        let decoded = try JSONDecoder().decode(OAuthTokenResponse.self, from: data)
        let expiresAt = decoded.expiresIn.map { UInt64(Date().timeIntervalSince1970) + $0 }
        let refresh = decoded.refreshToken?.isEmpty == false ? decoded.refreshToken : nil
        return DigitalOceanOAuthTokens(
            clientID: clientID,
            accessToken: decoded.accessToken,
            refreshToken: refresh,
            expiresAtUnix: expiresAt
        )
    }

    private static func formEncode(_ params: [(String, String)]) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return params.map { key, value in
            let encodedKey = key.addingPercentEncoding(withAllowedCharacters: allowed) ?? key
            let encodedValue = value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value
            return "\(encodedKey)=\(encodedValue)"
        }.joined(separator: "&")
    }

    private static func extractError(_ data: Data, status: Int) -> String {
        if let decoded = try? JSONDecoder().decode(OAuthErrorBody.self, from: data),
           let msg = decoded.errorDescription ?? decoded.message ?? decoded.error,
           !msg.isEmpty {
            return msg
        }
        return "HTTP \(status)"
    }
}

private struct OAuthRegisterResponse: Decodable {
    let clientId: String
    enum CodingKeys: String, CodingKey {
        case clientId = "client_id"
    }
}

private struct OAuthTokenResponse: Decodable {
    let accessToken: String
    let refreshToken: String?
    let expiresIn: UInt64?

    enum CodingKeys: String, CodingKey {
        case accessToken = "access_token"
        case refreshToken = "refresh_token"
        case expiresIn = "expires_in"
    }
}

private struct OAuthErrorBody: Decodable {
    let errorDescription: String?
    let message: String?
    let error: String?

    enum CodingKeys: String, CodingKey {
        case errorDescription = "error_description"
        case message
        case error
    }
}
