import PrismRuntime
import PrismUI
import SwiftUI

/// Where the agent sends the messages of a task or a webhook, with the Slack channels to choose from.
struct DeliveryField: View {
    let app: AppModel
    let id: String
    @Binding var to: DeliverTo
    @Binding var channels: [String]
    var problem: String?
    @Environment(\.theme) private var theme

    var body: some View {
        NamedPicker(id: id, title: "Send messages to", note: to == .none ? "It runs and sends no message, even when the run fails." : nil, selection: $to, choices: DeliverTo.allCases.map { ($0, $0.title) })
        if to == .slack { SlackChannelsField(app: app, chosen: channels) { channels = $0 } }
        if let problem { Text(problem).font(.callout).foregroundStyle(theme.err.color).control("problem:" + id, problem) }
    }
}
