import SwiftUI

struct TalkView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @EnvironmentObject private var connectionStore: ConnectionStore
    @EnvironmentObject private var assistantStore: AssistantStore

    @StateObject private var controller = VoiceSessionController()

    private let onDismiss: (() -> Void)?

    init(onDismiss: (() -> Void)? = nil) {
        self.onDismiss = onDismiss
    }

    private var assistantTitle: String {
        let emoji = connectionStore.agentEmoji ?? assistantStore.identity.emoji
        let name = connectionStore.agentName ?? assistantStore.identity.name
        return "\(emoji) \(name)"
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            captureModeBar
            Spacer()
            TalkAmbientStage(controller: controller, reduceMotion: reduceMotion)
            Spacer()
            if controller.captureOnlyMode && controller.hasCapturedContent {
                captureSubmitBanner
            }
            controls
        }
        .background(Color.black.ignoresSafeArea())
        .preferredColorScheme(.dark)
        .persistentSystemOverlays(.hidden)
        .task {
            await controller.start(
                chatStore: connectionStore.chatStore,
                assistantStore: assistantStore
            )
        }
        .onChange(of: connectionStore.chatStore.isStreaming) { _, isStreaming in
            controller.handleChatStateChange(
                isStreaming: isStreaming,
                messages: connectionStore.chatStore.messages,
                activeToolCalls: connectionStore.chatStore.activeToolCalls
            )
        }
        .onChange(of: connectionStore.chatStore.activeToolCalls.count) { _, _ in
            controller.handleChatStateChange(
                isStreaming: connectionStore.chatStore.isStreaming,
                messages: connectionStore.chatStore.messages,
                activeToolCalls: connectionStore.chatStore.activeToolCalls
            )
        }
        .onAppear {
            UIApplication.shared.isIdleTimerDisabled = true
        }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = false
            Task { await controller.end() }
        }
        .sensoryFeedback(.start, trigger: controller.phase == .listening) { _, now in now }
    }

    private var header: some View {
        VStack(spacing: MoltisTokens.Space.xxs) {
            Text(assistantTitle)
                .font(.headline)
                .foregroundStyle(.white)
                .lineLimit(1)
            if let started = controller.startedAt {
                TimelineView(.periodic(from: started, by: 1)) { context in
                    let elapsed = Duration.seconds(context.date.timeIntervalSince(started))
                    Text("Voice · \(elapsed.formatted(.time(pattern: .minuteSecond)))")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding(.horizontal, MoltisTokens.Space.xxxl)
        .padding(.top, MoltisTokens.Space.lg)
    }

    private var captureModeBar: some View {
        Button {
            withAnimation(.snappy) {
                controller.captureOnlyMode.toggle()
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                Image(systemName: controller.captureOnlyMode ? "note.text.badge.plus" : "waveform")
                    .font(.caption.weight(.semibold))
                Text(controller.captureOnlyMode ? "Capture Only · On" : "Capture Only · Off")
                    .font(.caption.weight(.semibold))
                if controller.captureOnlyMode && !controller.capturedNotes.isEmpty {
                    Text("\(controller.capturedNotes.count)")
                        .font(.caption2.weight(.bold).monospacedDigit())
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(MoltisTokens.Brand.accent, in: Capsule())
                }
            }
            .foregroundStyle(controller.captureOnlyMode ? .white : .secondary)
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.md)
            .moltisGlassCapsule()
        }
        .buttonStyle(.plain)
        .padding(.top, MoltisTokens.Space.lg)
        .accessibilityLabel("Toggle capture only mode")
    }

    private var captureSubmitBanner: some View {
        Button {
            Task { await controller.sendCapturedNotesAndSummarize() }
        } label: {
            Label("Send & Summarize", systemImage: "sparkles")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.white)
                .padding(.horizontal, MoltisTokens.Space.xxl)
                .padding(.vertical, MoltisTokens.Space.lg)
                .background(MoltisTokens.Brand.accent, in: Capsule())
        }
        .buttonStyle(.plain)
        .padding(.bottom, MoltisTokens.Space.xl)
    }

    private var controls: some View {
        HStack(spacing: MoltisTokens.Space.xxl) {
            let phase = controller.phase
            glassRoundButton(
                symbol: phase == .muted ? "mic.slash.fill" : "mic.fill",
                label: phase == .muted ? "Unmute microphone" : "Mute microphone"
            ) {
                await controller.toggleMute()
            }
            .disabled(phase != .listening && phase != .muted && phase != .starting)

            switch phase {
            case .speaking:
                glassRoundButton(symbol: "hand.raised.fill", label: "Interrupt speaking") {
                    await controller.interrupt()
                }
            case .working:
                glassRoundButton(symbol: "stop.fill", label: "Stop assistant") {
                    await controller.interrupt()
                }
            case .failed:
                glassRoundButton(symbol: "arrow.clockwise", label: "Try again") {
                    await controller.start(
                        chatStore: connectionStore.chatStore,
                        assistantStore: assistantStore
                    )
                }
            default:
                glassRoundButton(symbol: "arrow.up", label: "Send now") {
                    await controller.submitNow()
                }
                .disabled(!controller.hasCapturedContent)
            }

            Button {
                Task {
                    await controller.end()
                    if let onDismiss {
                        onDismiss()
                    } else {
                        dismiss()
                    }
                }
            } label: {
                Image(systemName: "xmark")
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(.white)
                    .frame(width: 64, height: 64)
                    .background(Color.red, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("End voice mode")
        }
        .padding(.bottom, MoltisTokens.Space.xxxl)
    }

    private func glassRoundButton(
        symbol: String,
        label: String,
        action: @escaping @MainActor () async -> Void
    ) -> some View {
        Button {
            Task { await action() }
        } label: {
            Image(systemName: symbol)
                .font(.title3.weight(.semibold))
                .foregroundStyle(.white)
                .frame(width: 56, height: 56)
                .moltisGlassCircle()
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

// MARK: - Ambient stage & waveforms

private struct TalkAmbientStage: View {
    @ObservedObject var controller: VoiceSessionController
    let reduceMotion: Bool

    private var tint: Color {
        switch controller.phase {
        case .listening, .starting:
            return .blue
        case .working:
            return MoltisTokens.Status.working
        case .speaking:
            return MoltisTokens.Brand.accent
        case .muted:
            return .gray
        case .failed:
            return MoltisTokens.Status.blocked
        }
    }

    private var amplitude: Double {
        switch controller.phase {
        case .listening:
            return 0.16 + 0.84 * controller.audioLevel
        case .speaking:
            return 0.88
        case .working:
            return 0.25
        case .starting:
            return 0.12
        case .muted, .failed:
            return 0.04
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                Circle()
                    .fill(tint.opacity(0.18))
                    .frame(width: 280, height: 280)
                    .blur(radius: 34)

                Circle()
                    .fill(
                        RadialGradient(
                            colors: [tint.opacity(0.45), tint.opacity(0.06), .clear],
                            center: .center,
                            startRadius: 12,
                            endRadius: 120
                        )
                    )
                    .frame(width: 190, height: 190)
                    .scaleEffect(reduceMotion ? 1.0 : 0.92 + amplitude * 0.18)

                if reduceMotion {
                    TalkWaveformCanvas(tint: tint, amplitude: amplitude, elapsedTime: 0)
                        .frame(height: 190)
                } else {
                    TimelineView(.animation) { context in
                        TalkWaveformCanvas(
                            tint: tint,
                            amplitude: amplitude,
                            elapsedTime: context.date.timeIntervalSinceReferenceDate
                        )
                    }
                    .frame(height: 190)
                    .animation(.smooth(duration: MoltisTokens.Motion.quick), value: amplitude)
                }
            }
            .padding(.horizontal, MoltisTokens.Space.xxl)
            .accessibilityHidden(true)

            Text(controller.phase.label)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(tint)
                .padding(.top, MoltisTokens.Space.md)

            captionView
                .font(.title3)
                .multilineTextAlignment(.center)
                .lineLimit(5)
                .padding(.horizontal, MoltisTokens.Space.xxxl)
                .padding(.top, MoltisTokens.Space.lg)
                .frame(height: 164, alignment: .top)
                .animation(.snappy, value: controller.phase)

            if let notice = controller.notice, !notice.isEmpty {
                Text(notice)
                    .font(.footnote)
                    .foregroundStyle(.orange)
                    .multilineTextAlignment(.center)
                    .lineLimit(3)
                    .padding(.horizontal, MoltisTokens.Space.xxxl)
            }
        }
    }

    @ViewBuilder
    private var captionView: some View {
        switch controller.phase {
        case .listening, .starting, .muted:
            if controller.captureOnlyMode {
                let preview = controller.combinedCapturePreview
                Text(preview.isEmpty ? "Dictate freely — notes collect here until you send." : preview)
                    .foregroundStyle(preview.isEmpty ? .tertiary : .secondary)
            } else {
                Text(controller.liveTranscript.isEmpty ? "Speak whenever you're ready…" : controller.liveTranscript)
                    .foregroundStyle(controller.liveTranscript.isEmpty ? .tertiary : .secondary)
            }
        case .working:
            if let tool = controller.activeToolDescription {
                Label("Running \(tool)…", systemImage: "terminal")
                    .foregroundStyle(.secondary)
            } else {
                Text(controller.liveTranscript.isEmpty ? "Thinking…" : controller.liveTranscript)
                    .foregroundStyle(.tertiary)
            }
        case .speaking:
            Text(
                "\(Text(controller.speakingSpokenPrefix).foregroundStyle(.tertiary)) "
                    + "\(Text(controller.speakingCurrentChunk).foregroundStyle(.primary))"
            )
        case .failed(let problem):
            Text(problem)
                .foregroundStyle(.secondary)
        }
    }
}

private struct TalkWaveLayer {
    let gain: Double
    let frequency: Double
    let phase: Double
    let speed: Double
    let opacity: Double

    static let defaults: [TalkWaveLayer] = [
        TalkWaveLayer(gain: 1.0, frequency: 1.6, phase: 0.0, speed: 2.2, opacity: 0.9),
        TalkWaveLayer(gain: 0.75, frequency: 2.3, phase: 1.2, speed: -1.7, opacity: 0.55),
        TalkWaveLayer(gain: 0.55, frequency: 3.1, phase: 2.4, speed: 2.9, opacity: 0.35),
        TalkWaveLayer(gain: 0.4, frequency: 1.1, phase: 3.3, speed: -1.1, opacity: 0.25)
    ]
}

private struct TalkWaveformCanvas: View {
    let tint: Color
    let amplitude: Double
    let elapsedTime: Double

    var body: some View {
        Canvas { context, size in
            let midY = size.height / 2
            for layer in TalkWaveLayer.defaults {
                var path = Path()
                for step in 0...140 {
                    let progress = Double(step) / 140.0
                    let envelope = sin(progress * .pi)
                    let angle = progress * .pi * 2 * layer.frequency + layer.phase + elapsedTime * layer.speed
                    let posY = midY + sin(angle) * midY * 0.82 * layer.gain * envelope * amplitude
                    let point = CGPoint(x: size.width * progress, y: posY)
                    if step == 0 {
                        path.move(to: point)
                    } else {
                        path.addLine(to: point)
                    }
                }
                context.stroke(
                    path,
                    with: .color(tint.opacity(layer.opacity)),
                    style: StrokeStyle(lineWidth: 3, lineCap: .round)
                )
            }
        }
    }
}
