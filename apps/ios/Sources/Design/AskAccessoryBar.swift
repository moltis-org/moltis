import SwiftUI
import UIKit

/// Floating bottom accessory bar above the phone tab bar (`tabViewBottomAccessory`
/// on iOS 26+, floating glass capsule fallback on iOS 18).
/// Shows assistant emoji/mark + "Ask Moltis anything…" + Voice Talk + Quick New Chat.
struct AskAccessoryBar: View {
    var assistantEmoji: String
    var assistantName: String?
    var enabled = true
    var onAsk: () -> Void
    var onVoiceTalk: () -> Void
    var onNewChat: () -> Void

    var body: some View {
        if #available(iOS 26.1, *) {
            AskAccessoryBarModern(
                assistantEmoji: assistantEmoji,
                assistantName: assistantName,
                enabled: enabled,
                onAsk: onAsk,
                onVoiceTalk: onVoiceTalk,
                onNewChat: onNewChat
            )
        } else {
            barContent
                .frame(height: 50)
                .moltisGlassCapsule()
                .shadow(color: .black.opacity(0.12), radius: 10, x: 0, y: 4)
                .padding(.horizontal, MoltisTokens.Space.xl)
        }
    }

    private var promptText: String {
        if let name = assistantName?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
            return "Ask \(name) anything…"
        }
        return "Ask Moltis anything…"
    }

    fileprivate var barContent: some View {
        HStack(spacing: 0) {
            Button(action: onAsk) {
                HStack(spacing: MoltisTokens.Space.md) {
                    Text(assistantEmoji)
                        .font(.system(size: MoltisTokens.Icon.md))
                        .frame(
                            width: MoltisTokens.Size.avatarSmall,
                            height: MoltisTokens.Size.avatarSmall
                        )
                    Text(promptText)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.leading, MoltisTokens.Space.xl)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .accessibilityLabel(promptText)
            .accessibilityIdentifier("askAccessoryPrompt")

            Button(action: onVoiceTalk) {
                Image(systemName: "waveform")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: MoltisTokens.Size.tapTarget)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Voice Talk")
            .accessibilityIdentifier("askAccessoryVoice")

            Divider()
                .padding(.vertical, MoltisTokens.Space.lg)

            Button(action: onNewChat) {
                Image(systemName: "square.and.pencil")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(MoltisTokens.Brand.accent)
                    .frame(width: 50)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("New Chat")
            .accessibilityIdentifier("askAccessoryNewChat")
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
    }
}

@available(iOS 26, *)
private struct AskAccessoryBarModern: View {
    var assistantEmoji: String
    var assistantName: String?
    var enabled: Bool
    var onAsk: () -> Void
    var onVoiceTalk: () -> Void
    var onNewChat: () -> Void

    @Environment(\.tabViewBottomAccessoryPlacement) private var placement

    private var folded: Bool { placement == .inline }

    var body: some View {
        ZStack {
            if !folded {
                AskAccessoryBar(
                    assistantEmoji: assistantEmoji,
                    assistantName: assistantName,
                    enabled: enabled,
                    onAsk: onAsk,
                    onVoiceTalk: onVoiceTalk,
                    onNewChat: onNewChat
                )
                .barContent
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(AccessoryFade(hidden: folded))
    }
}

/// Fades out the enclosing system glass capsule when the tab bar minimizes
/// on scroll down, matching SheprdRemote's AskAccessory behavior.
private struct AccessoryFade: UIViewRepresentable {
    var hidden: Bool

    func makeUIView(context: Context) -> FadeView {
        let view = FadeView()
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: FadeView, context: Context) {
        view.hides = hidden
    }

    static func dismantleUIView(_ view: FadeView, coordinator: ()) {
        view.hides = false
    }

    final class FadeView: UIView {
        private static let tallestBar: CGFloat = 100
        private weak var faded: UIView?
        var hides = false {
            didSet {
                if hides != oldValue {
                    apply()
                }
            }
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            apply()
        }

        private func apply() {
            let target = hides ? capsule : nil
            guard faded !== target else { return }
            let shown = faded
            faded = target
            let duration = hides ? MoltisTokens.Motion.leave : MoltisTokens.Motion.quick
            UIView.animate(withDuration: duration) {
                shown?.alpha = 1
                target?.alpha = 0
            }
        }

        private var capsule: UIView? {
            guard window != nil else { return nil }
            var outermost: UIView?
            var next = superview
            while let view = next, !(view is UIWindow), view.bounds.height < Self.tallestBar {
                outermost = view
                next = view.superview
            }
            return outermost
        }
    }
}

// MARK: - iOS 26 / iOS 18 bottom accessory modifier

extension View {
    @ViewBuilder
    func moltisTabBarBottomAccessory<Accessory: View>(
        isEnabled: Bool,
        @ViewBuilder content: @escaping () -> Accessory
    ) -> some View {
        if #available(iOS 26.1, *) {
            self
                .tabViewBottomAccessory(isEnabled: isEnabled) {
                    content()
                }
                .tabBarMinimizeBehavior(.onScrollDown)
        } else if #available(iOS 26, *) {
            self
                .tabBarMinimizeBehavior(.onScrollDown)
                .overlay(alignment: .bottom) {
                    if isEnabled {
                        content()
                            .padding(.bottom, 60)
                            .transition(.move(edge: .bottom).combined(with: .opacity))
                    }
                }
                .animation(.snappy(duration: MoltisTokens.Motion.quick), value: isEnabled)
        } else {
            self.overlay(alignment: .bottom) {
                if isEnabled {
                    content()
                        .padding(.bottom, 60)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                }
            }
            .animation(.snappy(duration: MoltisTokens.Motion.quick), value: isEnabled)
        }
    }
}
