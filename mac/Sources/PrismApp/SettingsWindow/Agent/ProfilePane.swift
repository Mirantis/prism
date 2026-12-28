import PrismRuntime
import PrismUI
import SwiftUI

struct ProfilePane: View {
    let app: AppModel
    @State private var details: Remote<AgentDetails>
    @State private var heartbeat: Remote<HeartbeatStatus>
    @State private var delivery: Remote<HeartbeatDelivery>
    @State private var document: DocumentField?

    init(app: AppModel) {
        self.app = app
        let client = app.chat.client
        _details = State(initialValue: Remote { try await client.details() })
        _heartbeat = State(initialValue: Remote { try await client.heartbeat() })
        _delivery = State(initialValue: Remote { try await client.heartbeatDelivery() })
    }

    var body: some View {
        if let document, let agent = details.value {
            DocumentEditor(app: app, field: document, agent: agent) {
                self.document = nil
                Task { await details.load() }
            }
        } else {
            Form { RemoteView(remote: details) { agent in sections(agent) } }
        }
    }

    private func deliver(_ to: DeliverTo, _ channels: [String]) {
        let client = app.chat.client
        delivery.change { _ = try await client.setHeartbeatDelivery(HeartbeatDelivery(deliverTo: to, channelIds: channels)) }
    }

    @ViewBuilder private func sections(_ agent: AgentDetails) -> some View {
        let client = app.chat.client
        Section {
            NamedField(id: "agent-name", title: "Name", value: agent.name) { name in
                guard !name.isEmpty else { return }
                details.change {
                    _ = try await client.rename(name)
                    await app.chat.loadAgent()
                }
            }
            NamedToggle(id: "verbose", title: "Verbose replies", note: "Sends the text of every step, not only the answer.",
                        isOn: Binding { agent.verbose } set: { on in details.change { try await client.setVerbose(on) } })
            NamedToggle(id: "locked-in", title: "Locked-in mode", note: "The agent can’t rewrite its own documents or change its long-term memory.",
                        isOn: Binding { agent.lockedIn } set: { on in details.change { try await client.setLockedIn(on) } })
        }
        Section("Documents") {
            ForEach(DocumentField.allCases) { field in
                PressButton("document:" + field.rawValue, field.title) { document = field } content: {
                    HStack {
                        SettingLabel(title: field.title, note: field.note)
                        Spacer()
                        Image(systemName: "chevron.right").foregroundStyle(.tertiary)
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
        }
        Section("Heartbeat") {
            RemoteView(remote: heartbeat) { status in HeartbeatRows(client: client, status: status, agent: agent, remote: heartbeat) }
            RemoteView(remote: delivery) { current in
                NamedPicker(id: "heartbeat-delivery", title: "Send messages to",
                            selection: Binding { current.deliverTo } set: { next in deliver(next, next == .slack ? current.channelIds : []) },
                            choices: DeliverTo.allCases.map { ($0, $0.title) })
                if current.deliverTo == .slack { SlackChannelsField(app: app, chosen: current.channelIds) { deliver(.slack, $0) } }
            }
        }
    }
}

extension DocumentField {
    var note: String {
        switch self {
        case .agentMd: "How the agent works, and what it may do without asking"
        case .soulMd: "Its character and its tone"
        case .userMd: "What it knows about you"
        case .heartbeatMd: "What it checks at every heartbeat"
        case .memoryMd: "What it always remembers"
        case .visionMd: "What it works toward"
        case .bootstrapMd: "What it does in its first conversation"
        }
    }
}
