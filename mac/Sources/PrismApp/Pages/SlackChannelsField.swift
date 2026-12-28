import PrismRuntime
import PrismUI
import SwiftUI

/// The linked Slack channels that messages go to. A chosen channel that is no longer linked stays in the list, so the person can clear it.
struct SlackChannelsField: View {
    let app: AppModel
    let chosen: [String]
    let choose: ([String]) -> Void
    @State private var remote: Remote<[ChannelMapping]>
    @Environment(\.theme) private var theme

    init(app: AppModel, chosen: [String], choose: @escaping ([String]) -> Void) {
        (self.app, self.chosen, self.choose) = (app, chosen, choose)
        let client = app.chat.client
        _remote = State(initialValue: Remote { try await client.channels("slack") })
    }

    var body: some View {
        RemoteView(remote: remote) { linked in
            ForEach(linked) { channel in toggle(channel.target, channel.title, note: channel.isMain ? "Main channel" : nil) }
            ForEach(chosen.filter { id in !linked.contains { $0.target == id } }, id: \.self) { toggle($0, $0, note: "Not linked") }
            if linked.isEmpty {
                LabeledContent {
                    PressButton("open-channels", "Channels…") { SettingsWindowController.show(app, pane: .channels) }
                } label: { SettingLabel(title: "No Slack channel is linked", note: "Messages go to your direct message.") }
            } else {
                Text("With none chosen, messages go to your direct message, or to the main channel.").font(.callout).foregroundStyle(theme.secondary.color)
            }
        }
    }

    private func toggle(_ id: String, _ title: String, note: String?) -> some View {
        NamedToggle(id: "slack-channel:" + id, title: title, note: note, isOn: Binding { chosen.contains(id) } set: { choose($0 ? chosen + [id] : chosen.filter { $0 != id }) })
            .toggleStyle(.checkbox)
    }
}
