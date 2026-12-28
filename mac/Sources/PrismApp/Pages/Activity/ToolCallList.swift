import PrismRuntime
import PrismText
import PrismUI
import SwiftUI

struct ToolCallList: View {
    let app: AppModel
    @State private var open: Set<String> = []
    @Environment(\.theme) private var theme

    var body: some View {
        PagedList(empty: "No tool calls yet.") { try await app.chat.client.toolCalls(cursor: $0) } row: { entry in
            PageRow {
                VStack(alignment: .leading, spacing: 8) {
                    PressButton("tool-call:" + entry.id, ToolCallText.name(entry.tool)) { open.formSymmetricDifference([entry.id]) } content: {
                        HStack(spacing: 10) {
                            Image(systemName: entry.success ? "checkmark.circle.fill" : "xmark.circle.fill").foregroundStyle(entry.success ? theme.ok.color : theme.err.color)
                            Text(ToolCallText.name(entry.tool)).fontWeight(.medium).foregroundStyle(theme.strong.color)
                            Text(entry.threadTitle ?? "").lineLimit(1).foregroundStyle(theme.secondary.color)
                            Spacer()
                            if let source = entry.triggeredBy.source { Text(source).font(.caption).padding(.horizontal, 7).padding(.vertical, 2).background(theme.selected.color, in: .capsule) }
                            Text(entry.timestamp.formatted(.relative(presentation: .named))).foregroundStyle(theme.secondary.color)
                            Image(systemName: "chevron.right").rotationEffect(.degrees(open.contains(entry.id) ? 90 : 0)).foregroundStyle(.tertiary)
                        }
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    if open.contains(entry.id) { ToolCallDetails(id: entry.id, call: entry.call) }
                }
            }
        }
    }
}

private extension MessageTrigger {
    /// What started the turn, when it was not the person.
    var source: String? {
        switch self {
        case .heartbeat: "Heartbeat"
        case .cronTask: "Task"
        case .goal: "Goal"
        case .webhook: "Webhook"
        case .agentMessage: "Agent"
        case .userInput, .other: nil
        }
    }
}
