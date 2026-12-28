import PrismRuntime
import PrismUI
import SwiftUI

/// The channels whose messages start a heartbeat.
struct HeartbeatTriggerSection: View {
    let app: AppModel
    let connection: String
    @State private var remote: Remote<[HeartbeatTrigger]>
    @State private var channel = ""
    @State private var name = ""
    @Environment(\.theme) private var theme

    init(app: AppModel, connection: String) {
        (self.app, self.connection) = (app, connection)
        _remote = State(initialValue: Remote { try await app.chat.client.heartbeatTriggers(user: app.chat.agent?.userId ?? "") })
    }

    private var user: String { app.chat.agent?.userId ?? "" }
    private static let pauses = [0, 30, 60, 300, 900, 3600]

    var body: some View {
        let client = app.chat.client
        Section {
            RemoteView(remote: remote) { list in
                ForEach(list) { trigger in
                    let apps = trigger.includeAppMessages ?? false
                    LabeledContent(trigger.slackChannelName.map { $0.hasPrefix("#") ? $0 : "#" + $0 } ?? trigger.slackChannelId) {
                        ConfirmButton(id: "remove-trigger:" + trigger.slackChannelId, title: "Remove", question: "Remove this trigger?") { remote.change { try await client.deleteHeartbeatTrigger(trigger.id, user: user) } }
                    }
                    NamedPicker(id: "trigger-pause:" + trigger.slackChannelId, title: "At most once every",
                                selection: Binding { trigger.throttleSeconds } set: { next in remote.change { try await client.updateHeartbeatTrigger(trigger.id, user: user, throttle: next, includeApps: apps) } },
                                choices: Set(Self.pauses + [trigger.throttleSeconds]).sorted().map { ($0, $0 == 0 ? "No limit" : Duration.seconds($0).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .wide))) })
                    NamedToggle(id: "trigger-apps:" + trigger.slackChannelId, title: "Other apps’ messages", note: "Bots and alerts that post in the channel start a heartbeat too.",
                                isOn: Binding { apps } set: { on in remote.change { try await client.updateHeartbeatTrigger(trigger.id, user: user, throttle: trigger.throttleSeconds, includeApps: on) } })
                }
                HStack {
                    TextField("Channel ID", text: $channel, prompt: Text("C0123ABCD")).control("trigger-channel", "Channel ID", value: channel, fill: { channel = $0 })
                    TextField("Channel name", text: $name, prompt: Text("alerts")).control("trigger-name", "Channel name", value: name, fill: { name = $0 })
                    PressButton("add-trigger", "Add") {
                        remote.change {
                            try await client.createHeartbeatTrigger(connection: connection, channel: channel.trimmed, name: name.trimmed.nonEmpty, user: user, throttle: 60, includeApps: true)
                            (channel, name) = ("", "")
                        }
                    }
                    .disabled(channel.trimmed.isEmpty)
                }
            }
        } header: { Text("Heartbeat triggers") } footer: { Text("A message in one of these channels starts a heartbeat, with the message as context.").foregroundStyle(theme.secondary.color) }
    }
}
