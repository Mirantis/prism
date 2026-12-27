import PrismChat
import PrismRuntime
import PrismUI
import SwiftUI

/// A conversation in the sidebar, with a mark while the agent works on it or waits for an answer.
struct ThreadRow: View {
    let thread: ConversationThread
    let chat: ChatModel
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 6) {
            Text(thread.displayName).lineLimit(1).truncationMode(.tail)
                .foregroundStyle(thread.titleIsPlaceholder == true ? theme.secondary.color : theme.body.color)
            Spacer(minLength: 4)
            if chat.waiting[thread.id] != nil {
                Image(systemName: "questionmark.circle.fill").foregroundStyle(theme.warn.color).accessibilityLabel("Waits for your answer")
            } else if let turn = chat.turns[thread.id] {
                Circle().fill(turn == .running ? theme.accent.color : theme.faint.color).frame(width: 7, height: 7)
                    .accessibilityLabel(turn == .running ? "Working" : "Queued")
            }
        }
        .help(thread.displayName)
    }
}
