import UIKit
import UserNotifications

struct SessionRoute: Equatable {
    let serverID: UUID
    let key: String

    var userInfo: [String: String] {
        ["serverID": serverID.uuidString, "sessionKey": key]
    }

    init(serverID: UUID, key: String) {
        self.serverID = serverID
        self.key = key
    }

    init?(userInfo: [AnyHashable: Any]) {
        guard let value = userInfo["serverID"] as? String,
              let serverID = UUID(uuidString: value),
              let key = userInfo["sessionKey"] as? String, !key.isEmpty else { return nil }
        self.init(serverID: serverID, key: key)
    }
}

enum SessionAlert: String {
    case reply
    case approval

    func request(server: ServerConnection, key: String, eventID: String) -> UNNotificationRequest {
        let route = SessionRoute(serverID: server.id, key: key)
        let content = UNMutableNotificationContent()
        content.title = self == .approval ? "Command approval requested" : "Reply ready"
        content.body = server.name
        content.userInfo = route.userInfo
        content.threadIdentifier = server.id.uuidString + "/" + key
        let identifier = Self.identifier(serverID: server.id, key: key, kind: self, eventID: eventID)
        return UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
    }

    static func identifier(serverID: UUID, key: String, kind: Self, eventID: String) -> String {
        let session = Data(key.utf8).base64EncodedString()
        return [serverID.uuidString, kind.rawValue, session, eventID].joined(separator: ":")
    }

    static func resolvedApprovals(
        in alerts: Set<String>, serverID: UUID, key: String, pendingIDs: [String]
    ) -> Set<String> {
        let prefix = identifier(serverID: serverID, key: key, kind: .approval, eventID: "")
        let pending = Set(pendingIDs.map { prefix + $0 })
        return alerts.filter { $0.hasPrefix(prefix) && !pending.contains($0) }
    }
}

@MainActor
final class SessionNotifications: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate, ObservableObject {
    @Published var opened: SessionRoute?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        return true
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list]
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse
    ) async {
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier,
              let route = SessionRoute(userInfo: response.notification.request.content.userInfo) else { return }
        await MainActor.run { opened = route }
    }

    func takeRoute(for serverID: UUID?, ready: Bool) -> SessionRoute? {
        guard ready, let route = opened, route.serverID == serverID else { return nil }
        opened = nil
        return route
    }

    static func post(_ kind: SessionAlert, server: ServerConnection, key: String, eventID: String) {
        guard UserDefaults.standard.bool(forKey: "sessionNotifications"),
              !key.isEmpty, !eventID.isEmpty else { return }
        let request = kind.request(server: server, key: key, eventID: eventID)
        UNUserNotificationCenter.current().add(request)
    }

    static func clearApproval(serverID: UUID, key: String, requestID: String) {
        let identifier = SessionAlert.identifier(serverID: serverID, key: key, kind: .approval, eventID: requestID)
        remove([identifier])
    }

    private static func requests() async -> [UNNotificationRequest] {
        let center = UNUserNotificationCenter.current()
        let pending = await center.pendingNotificationRequests()
        let delivered = await center.deliveredNotifications().map(\.request)
        return pending + delivered
    }

    static func identifiers() async -> Set<String> {
        await Set(requests().map(\.identifier))
    }

    static func clear(serverID: UUID? = nil) {
        Task {
            let identifiers = await requests().compactMap { request -> String? in
                guard let route = SessionRoute(userInfo: request.content.userInfo),
                      serverID == nil || route.serverID == serverID else { return nil }
                return request.identifier
            }
            remove(identifiers)
        }
    }

    static func remove(_ identifiers: [String]) {
        guard !identifiers.isEmpty else { return }
        let center = UNUserNotificationCenter.current()
        center.removePendingNotificationRequests(withIdentifiers: identifiers)
        center.removeDeliveredNotifications(withIdentifiers: identifiers)
    }
}
