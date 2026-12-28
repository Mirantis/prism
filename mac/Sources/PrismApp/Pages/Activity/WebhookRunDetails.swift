import PrismRuntime
import PrismText
import PrismUI
import SwiftUI

/// What a finished run did: its message, its time and its tool calls. An event that an earlier event's run took shows that run.
struct WebhookRunDetails: View {
    let app: AppModel
    let run: WebhookRun
    @State private var full: Remote<WebhookRun>
    @Environment(\.theme) private var theme

    init(app: AppModel, run: WebhookRun) {
        (self.app, self.run) = (app, run)
        let (client, id) = (app.chat.client, run.coalescedInto ?? run.id)
        _full = State(initialValue: Remote { try await client.webhookRun(id) })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if run.isGoing { Text("The run has not finished.").foregroundStyle(theme.secondary.color) } else { RemoteView(remote: full) { show($0) } }
        }
        .padding(.leading, 18)
    }

    @ViewBuilder private func show(_ value: WebhookRun) -> some View {
        if run.coalescedInto != nil {
            Text("Handled in one run with the \(value.event == "unknown" ? value.name : value.event) event from \(value.createdAt.formatted(.relative(presentation: .named))).").foregroundStyle(theme.secondary.color)
        }
        if let end = value.finishedAt {
            Text("Took " + Duration.seconds(max(0, end.timeIntervalSince(value.createdAt).rounded())).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .narrow))).foregroundStyle(theme.secondary.color)
        }
        if let error = value.error { Text(error).foregroundStyle(theme.err.color) } else if value.delivered == nil { Text("The run posted nothing.").foregroundStyle(theme.secondary.color) }
        if let posted = value.delivered {
            Text(posted.content).textSelection(.enabled).control("run-message", "Message", value: posted.content)
            if let message = value.message, message.inWebChat {
                PressButton("open-run-thread", "Open Conversation") { app.show(thread: message.threadId) }.buttonStyle(.link)
            }
            ForEach(Array(posted.toolCalls.enumerated()), id: \.offset) { index, call in
                DisclosureGroup(ToolCallText.name(call.tool)) { ToolCallDetails(id: "\(run.id)-\(index)", call: call) }
            }
        }
    }
}
