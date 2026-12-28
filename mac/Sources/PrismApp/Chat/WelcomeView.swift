import PrismUI
import SwiftUI

/// An empty conversation: a greeting and a few first messages to send with one press.
struct WelcomeView: View {
    private struct Suggestion { let symbol: String, title: String, prompt: String }
    private static let suggestions = [
        Suggestion(symbol: "sparkles", title: "What can you do?", prompt: "What can you do? Give me a short tour of your abilities."),
        Suggestion(symbol: "brain", title: "What do you remember about me?", prompt: "Summarize what you remember about me and my work."),
        Suggestion(symbol: "clock", title: "Send me a daily brief", prompt: "Every weekday at 9:00, send me a short summary of anything that needs my attention."),
        Suggestion(symbol: "waveform.path.ecg", title: "Keep an eye on something", prompt: "Help me set up a heartbeat check for something you should keep an eye on."),
    ]

    let app: AppModel
    let window: WindowModel
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 28) {
            VStack(spacing: 8) {
                PrismMark().frame(width: 46, height: 41).padding(.bottom, 10)
                Text(Self.greeting()).foregroundStyle(theme.secondary.color)
                Text("What shall we work on?").font(.system(size: 26, weight: .semibold)).foregroundStyle(theme.strong.color)
                if let folder = window.folder {
                    Label((folder as NSString).abbreviatingWithTildeInPath, systemImage: "folder").foregroundStyle(theme.secondary.color)
                }
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 230), spacing: 10)], spacing: 10) {
                ForEach(Array(Self.suggestions.enumerated()), id: \.offset) { index, suggestion in
                    PressButton("suggestion:\(index)", suggestion.title) { window.deliver(suggestion.prompt, []) } content: { card(suggestion) }
                        .buttonStyle(.plain)
                        .disabled(!window.composer.isConnected)
                }
            }
            .frame(maxWidth: 620)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func card(_ suggestion: Suggestion) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: suggestion.symbol).foregroundStyle(theme.accent.color).frame(width: 20)
            VStack(alignment: .leading, spacing: 3) {
                Text(suggestion.title).fontWeight(.medium).lineLimit(1).foregroundStyle(theme.strong.color)
                Text(suggestion.prompt).font(.callout).foregroundStyle(theme.secondary.color).lineLimit(2, reservesSpace: true)
            }
            Spacer(minLength: 0)
        }
        .multilineTextAlignment(.leading)
        .padding(12)
        .background(theme.card.color, in: .rect(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).stroke(theme.border.color) }
        .contentShape(.rect)
    }

    static func greeting(hour: Int = Calendar.current.component(.hour, from: Date())) -> String {
        switch hour {
        case 5..<12: "Good morning"
        case 12..<18: "Good afternoon"
        default: "Good evening"
        }
    }
}
