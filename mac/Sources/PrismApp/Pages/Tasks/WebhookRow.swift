import PrismRuntime
import PrismUI
import SwiftUI

struct WebhookRow: View {
    let app: AppModel
    let window: WindowModel
    let hook: WebhookSubscription
    let origin: String?
    let channels: [ChannelMapping]
    let change: (@escaping () async throws -> Void) -> Void
    @Environment(\.theme) private var theme

    private var address: String { (origin ?? "") + "/agents/webhooks/" + hook.name }

    private var details: String {
        ["Events: " + (hook.events?.nonEmpty ?? "all"), hook.deliverTo.sentence(hook.slackChannelIds, channels), hook.deliverOnly ? "without the agent" : nil].compactMap { $0 }.joined(separator: " · ")
    }

    var body: some View {
        PageRow {
            Toggle("", isOn: Binding { hook.isActive } set: { on in turn(on) }).toggleStyle(.switch).labelsHidden().controlSize(.small)
                .control("webhook-active:" + hook.name, hook.name, value: hook.isActive ? "on" : "off", press: { turn(!hook.isActive) })
            VStack(alignment: .leading, spacing: 3) {
                HStack {
                    Text(hook.name).fontWeight(.medium).foregroundStyle(theme.strong.color)
                    if hook.authType != "none" {
                        Label([hook.authType == "hmac" ? "Signature" : "Token", hook.authHeader].compactMap { $0 }.joined(separator: " in "), systemImage: "lock").font(.caption).foregroundStyle(theme.secondary.color)
                    } else { Label("No check of the sender", systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(theme.warn.color) }
                }
                if let text = hook.description, !text.isEmpty { Text(text).font(.callout).foregroundStyle(theme.secondary.color) }
                Text(details).font(.callout).foregroundStyle(theme.secondary.color)
                Text(address).font(.callout.monospaced()).textSelection(.enabled).lineLimit(1).truncationMode(.middle).foregroundStyle(theme.secondary.color)
            }
            Spacer()
            // Without the runtime's public address there is only a path, which no sender can use.
            if origin != nil { RowButton(id: "copy-webhook:" + hook.name, title: "Copy Address", symbol: "square.on.square") { Clipboard.copy(address) } }
            RowButton(id: "edit-webhook:" + hook.name, title: "Edit", symbol: "pencil") { window.panel = .webhook(hook) }
            ConfirmButton(id: "delete-webhook:" + hook.name, title: "Delete", question: "Delete this webhook?", symbol: "trash") { change { try await app.chat.client.deleteWebhook(hook.id) } }
        }
        .control("webhook:" + hook.name, hook.name, value: address)
    }

    private func turn(_ on: Bool) { change { _ = try await app.chat.client.updateWebhook(hook.id, ["isActive": .bool(on)]) } }
}
