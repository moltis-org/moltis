// Standalone macOS client for --pairing-only --confirm-on-client --client swift …
import Foundation

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ message: String) { description = message }
}

func setting(_ name: String) throws -> String {
    guard let value = ProcessInfo.processInfo.environment["TEST_RUNNER_MOLTIS_TEST_" + name],
          !value.isEmpty else { throw Failure("Missing " + name) }
    return value
}

struct Grant: Decodable {
    let port: UInt16
    let token: String
    let session: String
    let hostFingerprint: String
}

func control(
    _ action: String, code: String? = nil, status: Int = 204, authenticated: Bool = true
) async throws -> Data {
    let port = try setting("CONTROL_PORT")
    guard let url = URL(string: "http://127.0.0.1:\(port)/\(action)") else {
        throw Failure("Invalid control URL")
    }
    var request = URLRequest(url: url, timeoutInterval: 30)
    request.httpMethod = "POST"
    request.httpBody = code.map { Data($0.utf8) }
    if authenticated {
        request.setValue("Bearer " + (try setting("CONTROL_TOKEN")), forHTTPHeaderField: "Authorization")
    }
    let (data, response) = try await URLSession.shared.data(for: request)
    guard (response as? HTTPURLResponse)?.statusCode == status else {
        throw Failure("Unexpected result from " + action)
    }
    return data
}

typealias Socket = URLSessionWebSocketTask
typealias Object = [String: Any]

func rpc(_ socket: Socket, _ method: String, _ params: Object) async throws -> Object {
    let id = UUID().uuidString
    let frame: Object = ["type": "req", "id": id, "method": method, "params": params]
    let data = try JSONSerialization.data(withJSONObject: frame)
    guard let request = String(data: data, encoding: .utf8) else { throw Failure("Invalid RPC encoding") }
    try await socket.send(.string(request))
    while true {
        guard case let .string(text) = try await socket.receive(),
              let reply = try JSONSerialization.jsonObject(with: Data(text.utf8)) as? Object else {
            throw Failure("Invalid WebSocket frame")
        }
        guard reply["id"] as? String == id else { continue }
        guard reply["ok"] as? Bool == true, let payload = reply["payload"] as? Object else {
            throw Failure("RPC failed for " + method)
        }
        return payload
    }
}

struct Connection {
    let socket: Socket
    let id: String
    let history: Data

    init(_ grant: Grant) async throws {
        guard let url = URL(string: "ws://127.0.0.1:\(grant.port)/ws/chat") else {
            throw Failure("Invalid proxy URL")
        }
        var request = URLRequest(url: url, timeoutInterval: 10)
        request.setValue("Bearer " + grant.token, forHTTPHeaderField: "Authorization")
        let task = URLSession.shared.webSocketTask(with: request)
        task.resume()
        let hello = try await rpc(task, "connect", [
            "minProtocol": 4, "maxProtocol": 4, "role": "operator",
            "client": ["id": "relay-native", "version": "1", "platform": "macos", "mode": "operator"],
            "auth": ["api_key": grant.token]
        ])
        guard let server = hello["server"] as? Object, let connection = server["connId"] as? String else {
            throw Failure("Missing connection ID")
        }
        let expectedRole = try setting("RELAY") == "scoped" ? "assistant" : "tool_result"
        let selection = try await rpc(task, "sessions.switch", ["key": grant.session])
        guard let entry = selection["entry"] as? Object, entry["key"] as? String == grant.session,
              let rows = selection["history"] as? [Object],
              let run = rows.first?["run_id"] as? String, !run.isEmpty,
              rows.first?["role"] as? String == "user",
              rows.contains(where: { $0["role"] as? String == expectedRole && $0["run_id"] as? String == run })
        else { throw Failure("Missing paired transcript") }
        socket = task
        id = connection
        history = try JSONSerialization.data(withJSONObject: rows, options: .sortedKeys)
    }

    func requireLoss() async throws {
        let deadline = ContinuousClock.now + .seconds(5)
        let guardTask = Task { [socket] in
            try await Task.sleep(until: deadline, clock: .continuous)
            socket.cancel()
        }
        defer { guardTask.cancel() }
        do {
            while true { _ = try await socket.receive() }
        } catch {
            guard ContinuousClock.now < deadline else { throw Failure("Live socket did not close") }
        }
    }
}

// On loopback, open independent HTTP connections while node and chat occupy
// two of the four relay slots. Check both responses and the original socket.
func concurrentRequests(_ grant: Grant, connection: Connection) async throws {
    guard let base = URL(string: "http://127.0.0.1:\(grant.port)") else {
        throw Failure("Invalid proxy URL")
    }
    try await withThrowingTaskGroup(of: Void.self) { group in
        for index in 0..<4 {
            group.addTask {
                let upload = index == 0
                let path = upload ? "api/sessions/\(grant.session)/upload" : "graphql"
                var request = URLRequest(url: base.appending(path: path), timeoutInterval: 15)
                request.httpMethod = "POST"
                request.setValue("Bearer " + grant.token, forHTTPHeaderField: "Authorization")
                request.setValue("close", forHTTPHeaderField: "Connection")
                if upload {
                    request.setValue("proof.txt", forHTTPHeaderField: "X-Filename")
                    request.setValue("text/plain", forHTTPHeaderField: "Content-Type")
                    request.httpBody = Data("Native relay upload".utf8)
                } else {
                    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
                    request.httpBody = try JSONSerialization.data(withJSONObject: [
                        "query": "{ sessions { list { key } } }"
                    ])
                }
                let session = URLSession(configuration: .ephemeral)
                defer { session.finishTasksAndInvalidate() }
                let (data, response) = try await session.data(for: request)
                guard (response as? HTTPURLResponse)?.statusCode == 200,
                      let result = try JSONSerialization.jsonObject(with: data) as? Object else {
                    throw Failure("Concurrent HTTP request failed")
                }
                if upload {
                    guard result["ok"] as? Bool == true, result["size"] as? Int == request.httpBody?.count
                    else { throw Failure("Wrong uploaded file size") }
                } else {
                    guard let payload = result["data"] as? Object, let sessions = payload["sessions"] as? Object,
                          let list = sessions["list"] as? [Object],
                          list.contains(where: { $0["key"] as? String == grant.session })
                    else { throw Failure("Session missing from concurrent query") }
                }
            }
        }
        try await group.waitForAll()
    }
    let selection = try await rpc(connection.socket, "sessions.switch", ["key": grant.session])
    guard let rows = selection["history"] as? [Object],
          try JSONSerialization.data(withJSONObject: rows, options: .sortedKeys) == connection.history
    else { throw Failure("Chat history changed during upload") }
    print("Concurrent upload and three GraphQL queries passed while the original chat stayed connected")
}

func checkScopedGrant(_ grant: Grant, connection: Connection) async throws {
    _ = try await control("approved", status: 409)
    _ = try await control("approval")
    let socket = connection.socket
    let pending = try await rpc(socket, "exec.approval.request", ["sessionKey": grant.session])
    guard let rows = pending["requests"] as? [Object], rows.count == 1,
          let row = rows.first, let request = row["id"] as? String,
          row["session_key"] as? String == grant.session,
          row["command"] as? String == "Review test attachment"
    else { throw Failure("Missing host approval") }
    _ = try await rpc(socket, "exec.approval.resolve", ["requestId": request, "decision": "approved"])
    _ = try await control("approved")
    let rejected = try await rpc(socket, "chat.send", ["sessionKey": grant.session, "text": "Review this"])
    guard rejected["ok"] as? Bool == false, rejected["rejected"] as? Bool == true,
          rejected["reason"] as? String == "Message rejected", rejected.count == 3
    else { throw Failure("Expected a sanitized rejection") }
    print("Host observed approval and the blocked turn kept a public rejection")
}

func exercise() async throws {
    let code = try setting("PAIRING_CODE")
    guard code.utf8.count == 6, code.allSatisfy(\.isNumber),
          (try? setting("TOKEN")) == nil, (try? setting("PORT")) == nil else {
        throw Failure("Expected a pending device without credentials")
    }
    _ = try await control("confirm", code: code, status: 401, authenticated: false)
    _ = try await control("confirm", code: "1", status: 400)
    _ = try await control("revoke", status: 409)
    let response = try await control("confirm", code: code, status: 200)
    let grant = try JSONDecoder().decode(Grant.self, from: response)
    guard grant.hostFingerprint == (try setting("HOST_FINGERPRINT")) else {
        throw Failure("Host identity changed")
    }
    _ = try await control("confirm", code: code, status: 409)
    let first = try await Connection(grant)
    if try setting("RELAY") == "scoped" {
        try await checkScopedGrant(grant, connection: first)
    } else if try setting("RELAY") == "local" {
        try await concurrentRequests(grant, connection: first)
    }
    _ = try await control("restart")
    try await first.requireLoss()
    let second = try await Connection(grant)
    guard first.id != second.id, first.history == second.history else {
        throw Failure("Expected a new connection and identical transcript")
    }
    print("Swift confirmed the grant and recovered the same transcript on a new connection")
    _ = try await control("revoke")
    try await second.requireLoss()
    print("Swift observed live revocation")
    do {
        _ = try await Connection(grant)
    } catch {
        let failure = error as NSError
        guard failure.domain == NSURLErrorDomain,
              [NSURLErrorNetworkConnectionLost, NSURLErrorCannotConnectToHost].contains(failure.code)
        else { throw error }
        print("Swift observed refused reconnect")
        return
    }
    throw Failure("Revoked grant still connected")
}

do {
    try await exercise()
} catch let failure as Failure {
    print(failure.description)
    exit(1)
} catch {
    // Never print requests, response bodies or credentials.
    let error = error as NSError
    print("Native client failed (\(error.domain) \(error.code))")
    exit(1)
}
