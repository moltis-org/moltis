import Foundation
import LocalAuthentication
import SwiftUI
import UIKit

/// Manages biometric (Face ID / Touch ID) app lock and privacy name hiding.
@MainActor
final class AppLockManager: ObservableObject {
    typealias Authenticator = @MainActor (_ reason: String) async throws -> Bool

    static let enabledStorageKey = "moltisAppLockEnabled"
    static let hidesNamesStorageKey = "moltisPrivacyHidesNames"

    @Published var isEnabled: Bool {
        didSet {
            defaults.set(isEnabled, forKey: Self.enabledStorageKey)
            if !isEnabled {
                isLocked = false
                lastError = nil
            }
        }
    }

    @Published var hidesNames: Bool {
        didSet {
            defaults.set(hidesNames, forKey: Self.hidesNamesStorageKey)
        }
    }

    @Published private(set) var isLocked: Bool
    @Published private(set) var isUnlocking = false
    @Published private(set) var lastError: String?

    private let defaults: UserDefaults
    private let authenticator: Authenticator

    init(
        defaults: UserDefaults = .standard,
        authenticator: Authenticator? = nil
    ) {
        self.defaults = defaults
        let enabled = defaults.bool(forKey: Self.enabledStorageKey)
        self.isEnabled = enabled
        self.hidesNames = defaults.bool(forKey: Self.hidesNamesStorageKey)
        self.isLocked = enabled
        self.authenticator = authenticator ?? Self.defaultAuthenticate
    }

    /// True whenever sensitive conversation titles or previews should be masked.
    var shouldRedactContent: Bool {
        isLocked || hidesNames
    }

    /// Masks `text` when app lock or privacy redaction is active.
    func displayText(_ text: String, placeholder: String = "Private conversation") -> String {
        shouldRedactContent ? placeholder : text
    }

    var biometryType: LABiometryType {
        let context = LAContext()
        var error: NSError?
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
        return context.biometryType
    }

    var biometryDisplayName: String {
        switch biometryType {
        case .faceID: "Face ID"
        case .touchID: "Touch ID"
        case .opticID: "Optic ID"
        default: "Passcode"
        }
    }

    var biometrySymbol: String {
        switch biometryType {
        case .faceID: "faceid"
        case .touchID: "touchid"
        case .opticID: "opticid"
        default: "lock.shield"
        }
    }

    func handleScenePhase(_ phase: ScenePhase) {
        guard isEnabled else {
            isLocked = false
            return
        }
        switch phase {
        case .background:
            lock()
        case .active, .inactive:
            break
        @unknown default:
            break
        }
    }

    func lock() {
        guard isEnabled else { return }
        isLocked = true
        lastError = nil
    }

    @discardableResult
    func unlock() async -> Bool {
        guard isLocked else { return true }
        guard !isUnlocking else { return false }
        isUnlocking = true
        lastError = nil
        defer { isUnlocking = false }

        do {
            let passed = try await authenticator("Unlock Moltis")
            if passed {
                isLocked = false
                lastError = nil
                return true
            }
            lastError = "Authentication did not complete."
            return false
        } catch {
            lastError = error.localizedDescription
            return false
        }
    }

    private static func defaultAuthenticate(reason: String) async throws -> Bool {
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            if let authError { throw authError }
            return false
        }
        return try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
    }
}

/// Full-screen privacy veil shown while `AppLockManager.isLocked` is true.
struct AppLockOverlayView: View {
    @ObservedObject var lockManager: AppLockManager
    var assistantEmoji: String = "\u{1F916}"

    var body: some View {
        ZStack {
            Rectangle()
                .fill(.ultraThinMaterial)
                .ignoresSafeArea()

            VStack(spacing: MoltisTokens.Space.xl) {
                Text(assistantEmoji)
                    .font(.system(size: 56))
                    .frame(width: 88, height: 88)
                    .moltisGlassCircle()
                    .accessibilityHidden(true)

                VStack(spacing: MoltisTokens.Space.xs) {
                    Text("Moltis is Locked")
                        .font(.title2.weight(.semibold))
                    Text("Authenticate with \(lockManager.biometryDisplayName) to view your assistant.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }

                if let error = lockManager.lastError {
                    Text(error)
                        .font(.footnote)
                        .foregroundStyle(MoltisTokens.StatusInk.blocked)
                        .multilineTextAlignment(.center)
                }

                Button {
                    Task { await lockManager.unlock() }
                } label: {
                    Label(
                        "Unlock with \(lockManager.biometryDisplayName)",
                        systemImage: lockManager.biometrySymbol
                    )
                    .font(.headline)
                    .padding(.horizontal, MoltisTokens.Space.xl)
                    .padding(.vertical, MoltisTokens.Space.sm)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.accent)
                .disabled(lockManager.isUnlocking)
            }
            .padding(MoltisTokens.Space.xxxl)
        }
        .accessibilityElement(children: .contain)
        .task {
            await lockManager.unlock()
        }
    }
}

/// Presents `AppLockOverlayView` in a dedicated top-level `UIWindow` above all
/// sheets, full-screen covers, and alerts so presented views can never bypass App Lock.
struct AppLockWindowHost: UIViewRepresentable {
    @ObservedObject var lockManager: AppLockManager
    var assistantEmoji: String

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeUIView(context: Context) -> HostView {
        let view = HostView()
        view.isHidden = true
        view.isUserInteractionEnabled = false
        view.onWindowChange = { [weak coordinator = context.coordinator] scene in
            coordinator?.update(scene: scene, lockManager: lockManager, assistantEmoji: assistantEmoji)
        }
        return view
    }

    func updateUIView(_ uiView: HostView, context: Context) {
        uiView.onWindowChange = { [weak coordinator = context.coordinator] scene in
            coordinator?.update(scene: scene, lockManager: lockManager, assistantEmoji: assistantEmoji)
        }
        context.coordinator.update(
            scene: uiView.window?.windowScene,
            lockManager: lockManager,
            assistantEmoji: assistantEmoji
        )
    }

    static func dismantleUIView(_ uiView: HostView, coordinator: Coordinator) {
        coordinator.teardown()
    }

    final class HostView: UIView {
        var onWindowChange: ((UIWindowScene?) -> Void)?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            onWindowChange?(window?.windowScene)
        }
    }

    @MainActor
    final class Coordinator {
        private var lockWindow: UIWindow?

        func update(scene: UIWindowScene?, lockManager: AppLockManager, assistantEmoji: String) {
            guard lockManager.isLocked else {
                teardown()
                return
            }
            guard let targetScene = scene ?? activeWindowScene() else { return }
            let rootView = AppLockOverlayView(lockManager: lockManager, assistantEmoji: assistantEmoji)
            if let existing = lockWindow {
                if let host = existing.rootViewController as? UIHostingController<AppLockOverlayView> {
                    host.rootView = rootView
                }
                existing.isHidden = false
                existing.makeKeyAndVisible()
                return
            }
            let window = UIWindow(windowScene: targetScene)
            window.windowLevel = .alert + 1
            window.backgroundColor = .clear
            let host = UIHostingController(rootView: rootView)
            host.view.backgroundColor = .clear
            window.rootViewController = host
            window.makeKeyAndVisible()
            lockWindow = window
        }

        func teardown() {
            lockWindow?.isHidden = true
            lockWindow?.rootViewController = nil
            lockWindow = nil
        }

        private func activeWindowScene() -> UIWindowScene? {
            UIApplication.shared.connectedScenes
                .compactMap { $0 as? UIWindowScene }
                .first { $0.activationState == .foregroundActive }
                ?? UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        }
    }
}
