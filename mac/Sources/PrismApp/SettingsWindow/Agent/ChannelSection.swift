import PrismRuntime
import PrismUI
import SwiftUI

/// The conversations of one workspace that are linked to the agent: a direct message, or channels.
struct ChannelSection: View {
    private struct Links: Sendable { let link: ChannelLink; let channels: [ChannelMapping] }

    let app: AppModel
    let platform: String
    let name: String
    let workspace: ChannelWorkspace
    @State private var remote: Remote<Links>
    @State private var code: (kind: RuntimeClient.LinkKind, text: String)?
    @Environment(\.theme) private var theme

    init(app: AppModel, platform: String, name: String, workspace: ChannelWorkspace) {
        (self.app, self.platform, self.name, self.workspace) = (app, platform, name, workspace)
        let client = app.chat.client
        _remote = State(initialValue: Remote { Links(link: try await client.link(platform), channels: try await client.channels(platform)) })
    }

    var body: some View {
        Section("\(name): \(workspace.title)") {
            RemoteView(remote: remote) { value in
                if value.link.hasDmMapping {
                    LabeledContent("Linked to a direct message with " + (value.link.slackUserId ?? "you")) {
                        ConfirmButton(id: "unlink-dm", title: "Unlink", question: "You will no longer receive the agent’s messages there. Unlink it?") { remote.change { try await app.chat.client.unlinkDM(platform) } }
                    }
                }
                ForEach(value.channels) { channel($0) }
                if let code { waiting(code) } else { buttons(value) }
            }
        }
        // A code is used in the channel, so the list is read again until it is.
        .task(id: code?.text) {
            guard code != nil else { return }
            let before = remote.value
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(3))
                await remote.load()
                if remote.value?.channels.count != before?.channels.count || remote.value?.link.hasDmMapping != before?.link.hasDmMapping { code = nil }
            }
        }
    }

    private func channel(_ item: ChannelMapping) -> some View {
        LabeledContent {
            HStack {
                if !item.isMain { PressButton("main-channel:" + item.target, "Make Main") { remote.change { try await app.chat.client.setMainChannel(platform, item.target) } } }
                ConfirmButton(id: "unlink:" + item.target, title: "Unlink", question: "Unlink this channel?") { remote.change { try await app.chat.client.unlinkChannel(platform, item.target) } }
            }
        } label: { SettingLabel(title: item.title, note: item.isMain ? "Main channel. Heartbeat messages go here." : nil) }
    }

    /// One agent has either a direct message or channels.
    @ViewBuilder private func buttons(_ value: Links) -> some View {
        HStack {
            if value.channels.isEmpty, !value.link.hasDmMapping { PressButton("link-dm", "Link a Direct Message") { ask(.directMessage) } }
            if !value.link.hasDmMapping { PressButton("link-channel", "Add a Channel") { ask(.channel) } }
        }
    }

    private func waiting(_ code: (kind: RuntimeClient.LinkKind, text: String)) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(instruction(code.kind))
            HStack {
                Text(code.text).font(.system(size: 22, weight: .semibold, design: .monospaced)).textSelection(.enabled)
                PressButton("copy-code", "Copy code", symbol: "square.on.square") { Clipboard.copy(code.text) }.buttonStyle(.borderless)
                Spacer()
                PressButton("cancel-code", "Cancel") { self.code = nil }
            }
            Text("It works for 15 minutes.").font(.callout).foregroundStyle(theme.secondary.color)
        }
        .control("link-code", "Code", value: code.text)
    }

    /// In a Teams channel the agent reads only the messages that mention it.
    private func instruction(_ kind: RuntimeClient.LinkKind) -> String {
        let agent = app.chat.agent?.name ?? "the agent"
        if kind == .directMessage { return "Send this code to \(agent) in a direct message:" }
        return platform == "teams" ? "Add \(agent) to the channel, then @mention it with this code:" : "Invite \(agent) to the channel, then paste this code there:"
    }

    private func ask(_ kind: RuntimeClient.LinkKind) {
        guard let agent = app.chat.agent else { return }
        remote.change { code = (kind, try await app.chat.client.verificationCode(platform, kind, connection: workspace.connectionId, agent: agent)) }
    }
}
