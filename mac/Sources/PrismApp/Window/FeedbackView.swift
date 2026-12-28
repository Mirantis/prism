import PrismUI
import SwiftUI

/// `/feedback`: a message to the Prism team.
struct FeedbackView: View {
    private static let longest = 4000
    private static let kinds = [("feedback", "Feedback"), ("feature_request", "Feature request"), ("problem", "Bug report")]

    let app: AppModel
    let window: WindowModel
    @State private var kind = "feedback"
    @State private var text = ""
    @State private var isSending = false
    @State private var error: String?
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Send feedback to the Prism team").font(.headline).foregroundStyle(theme.strong.color)
            Picker("Kind", selection: $kind) { ForEach(Self.kinds, id: \.0) { Text($0.1).tag($0.0) } }
                .fixedSize()
                .control("feedback-kind", "Kind", value: kind, fill: { kind = $0 })
            TextEditor(text: $text)
                .font(.body)
                .scrollContentBackground(.hidden)
                .padding(8)
                .frame(height: 140)
                .background(theme.card.color, in: .rect(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).stroke(theme.border.color) }
                .onChange(of: text) { if text.count > Self.longest { text = String(text.prefix(Self.longest)) } }
                .accessibilityLabel("Message")
                .control("feedback-text", "Message", value: text, fill: { text = $0 })
            Text("The Prism team reads your feedback but does not reply. Leave out secrets, personal data and customer data.")
                .font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true)
            if let error { Text(error).foregroundStyle(theme.err.color) }
            HStack {
                Spacer()
                PressButton("feedback-cancel", "Cancel", role: .cancel) { window.panel = nil }.keyboardShortcut(.cancelAction)
                PressButton("feedback-send", isSending ? "Sending…" : "Send", action: send)
                    .keyboardShortcut(.defaultAction)
                    .disabled(isSending || text.allSatisfy(\.isWhitespace))
            }
        }
        .padding(20)
        .frame(width: 460)
    }

    private func send() {
        isSending = true
        Task {
            do {
                try await app.chat.client.sendFeedback(kind: kind, text: text.trimmingCharacters(in: .whitespacesAndNewlines))
                window.panel = nil
                window.conversation?.addNote("Sent to the Prism team.")
            } catch {
                self.error = error.localizedDescription
                isSending = false
            }
        }
    }
}
