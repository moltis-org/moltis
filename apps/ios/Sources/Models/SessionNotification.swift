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

    static func post(title: String, server: ServerConnection, key: String, eventID: String) {
        guard UserDefaults.standard.bool(forKey: "sessionNotifications") else { return }
        let route = SessionRoute(serverID: server.id, key: key)
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = server.name
        content.userInfo = route.userInfo
        let identifier = [server.id.uuidString, key, eventID].joined(separator: "/")
        UNUserNotificationCenter.current().add(.init(identifier: identifier, content: content, trigger: nil))
    }
}
