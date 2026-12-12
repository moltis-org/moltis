import Foundation

struct SavedSessionSelection {
    let serverID: UUID
    var defaults: UserDefaults = .standard

    private var storageKey: String { "selected_session." + serverID.uuidString }

    var key: String { defaults.string(forKey: storageKey) ?? "main" }

    func save(_ key: String) {
        defaults.set(key, forKey: storageKey)
    }

    func remove() {
        defaults.removeObject(forKey: storageKey)
    }
}
