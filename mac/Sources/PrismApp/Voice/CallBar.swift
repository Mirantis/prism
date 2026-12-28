import PrismUI
import PrismVoice
import SwiftUI

/// The voice chat that is under way: how long, what is said now, mute and hang up.
struct CallBar: View {
    let app: AppModel
    let call: VoiceCall
    /// True in a conversation that the call is not about.
    let isElsewhere: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                LevelDot(level: call.level)
                VStack(alignment: .leading, spacing: 1) {
                    Text(call.status == .live ? "Voice chat" : "Connecting…").fontWeight(.medium).foregroundStyle(theme.strong.color)
                    if let start = call.startedAt { Text(start, style: .timer).font(.callout).monospacedDigit().foregroundStyle(theme.secondary.color) }
                }
                Spacer()
                if isElsewhere, let thread = call.thread { PressButton("show-call", "Show Conversation") { app.show(thread: thread) }.font(.callout) }
                PressButton("mute", call.isMuted ? "Unmute" : "Mute", symbol: call.isMuted ? "mic.slash.fill" : "mic.fill") { call.isMuted.toggle() }.disabled(call.isNarrating)
                PressButton("hang-up", "End voice chat") { Task { await call.stop() } } content: { Image(systemName: "phone.down.fill").foregroundStyle(theme.err.color) }
            }
            .buttonStyle(.borderless)
            .font(.system(size: 15))
            ForEach(isElsewhere ? [] : ["user", "agent"], id: \.self) { role in
                if let caption = call.captions[role] {
                    Text(spoken(caption)).font(.callout).lineLimit(3).truncationMode(.head)
                        .foregroundStyle(role == "user" ? theme.secondary.color : theme.body.color)
                        .control("caption:" + role, role == "user" ? "You say" : "The agent says", value: caption.text)
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .surface(cornerRadius: 18, app: app)
        .control("call", "Voice chat", value: call.status == .live ? "live" : "starting")
    }

    /// The words that are still to be spoken are fainter.
    private func spoken(_ caption: (text: String, heard: Int?)) -> AttributedString {
        var text = AttributedString(caption.text)
        guard let heard = caption.heard else { return text }
        let index = text.unicodeScalars.index(text.startIndex, offsetBy: min(heard, text.unicodeScalars.count))
        text[index...].foregroundColor = theme.faint.color
        return text
    }
}

/// Grows with the loudness of the microphone.
struct LevelDot: View {
    let level: Float
    @Environment(\.theme) private var theme

    var body: some View {
        Circle().fill(theme.accent.color.opacity(0.25)).frame(width: 30, height: 30).scaleEffect(0.6 + CGFloat(level) * 0.6)
            .overlay { Circle().fill(theme.accent.color).frame(width: 12, height: 12) }
            .accessibilityHidden(true)
    }
}
