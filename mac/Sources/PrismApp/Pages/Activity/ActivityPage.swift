import PrismRuntime
import PrismUI
import SwiftUI

/// What the agent did, and what it cost.
struct ActivityPage: View {
    enum Part: String, CaseIterable { case usage = "Usage", spending = "Spending", tools = "Tool Calls", webhooks = "Webhook Runs" }

    let app: AppModel
    let window: WindowModel
    @State private var part = Part.usage

    var body: some View {
        PageLayout(title: "Activity", note: "What the agent did, and what it cost.") {
            NamedPicker(id: "activity-part", title: "", selection: $part, choices: Part.allCases.map { ($0, $0.rawValue) }).pickerStyle(.segmented).fixedSize()
        } content: {
            switch part {
            case .usage: UsageView(client: app.chat.client)
            case .spending: SpendingView(app: app, window: window)
            case .tools: ToolCallList(app: app)
            case .webhooks: WebhookRunList(app: app)
            }
        }
    }
}
