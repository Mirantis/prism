import PrismRuntime
import PrismUI
import SwiftUI

/// What the agent does without being asked: its scheduled tasks and its webhooks.
struct TasksPage: View {
    private struct Hooks: Sendable { let receiver: WebhookReceiver; let list: [WebhookSubscription] }

    let app: AppModel
    let window: WindowModel
    @State private var tasks: Remote<[ScheduledTask]>
    @State private var hooks: Remote<Hooks>
    /// For the names of the channels that messages go to.
    @State private var channels: [ChannelMapping] = []
    @Environment(\.theme) private var theme

    init(app: AppModel, window: WindowModel) {
        (self.app, self.window) = (app, window)
        let client = app.chat.client
        _tasks = State(initialValue: Remote { try await client.tasks() })
        _hooks = State(initialValue: Remote { Hooks(receiver: try await client.webhookReceiver(), list: try await client.webhooks()) })
    }

    var body: some View {
        PageLayout(title: "Tasks", note: "What the agent does on a schedule, or when something happens.") {
            PressButton("new-task", "New Task") { window.panel = .task(nil) }.buttonStyle(.borderedProminent)
        } content: {
            PageCard(title: "Scheduled") {
                RemoteView(remote: tasks) { list in
                    ForEach(list) { TaskRow(app: app, window: window, task: $0, remote: tasks, channels: channels) }
                    if list.isEmpty { EmptyRow(text: "No tasks yet. Make one here, or ask the agent to do something every day.") }
                }
            }
            RemoteView(remote: hooks) { value in webhooks(value) }
        }
        .task { channels = (try? await app.chat.client.channels("slack")) ?? [] }
        .onChange(of: window.edits) {
            Task {
                await tasks.load()
                await hooks.load()
            }
        }
    }

    private func webhooks(_ value: Hooks) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Webhooks").font(.headline).foregroundStyle(theme.strong.color)
                Spacer()
                PressButton("new-webhook", "New Webhook") { window.panel = .webhook(nil) }
            }
            PageCard {
                PageRow {
                    NamedToggle(id: "webhook-receiver", title: "Receive webhooks", note: "Other services start the agent by calling an address. Port \(String(value.receiver.port)).",
                                isOn: Binding { value.receiver.enabled } set: { on in hooks.change { try await app.chat.client.setWebhookReceiver(on) } })
                        .toggleStyle(.switch)
                }
                if value.receiver.enabled, origin(value.receiver) == nil, !value.list.isEmpty {
                    PageRow { Text("Put your public address in front of the paths below.").font(.callout).foregroundStyle(theme.secondary.color) }
                }
                ForEach(value.list) { WebhookRow(app: app, window: window, hook: $0, origin: origin(value.receiver), channels: channels, change: hooks.change) }
                if value.list.isEmpty { EmptyRow(text: "No webhooks yet.") }
            }
        }
    }

    /// The public address, or the runtime's own port when it is on this Mac.
    private func origin(_ receiver: WebhookReceiver) -> String? {
        receiver.publicUrl ?? (app.isRuntimeLocal ? "http://\(app.address.host() ?? "localhost"):\(receiver.port)" : nil)
    }
}
