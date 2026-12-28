import PrismRuntime
import PrismUI
import SwiftUI

/// Makes a webhook, or edits one. The secret is never read back, so an empty field keeps it.
struct WebhookEditor: View {
    let app: AppModel
    let hook: WebhookSubscription?
    let close: (_ saved: Bool) -> Void
    @State private var values: [String: String] = [:]
    @State private var deliverTo = DeliverTo.all
    @State private var deliverOnly = false
    @State private var channels: [String] = []
    @State private var problems: [String: String] = [:]
    @State private var problem: String?
    @State private var isSaving = false
    @Environment(\.theme) private var theme

    private var auth: String { values["authType"] ?? "token" }

    var body: some View {
        EditorSheet(title: hook.map { "Edit “\($0.name)”" } ?? "New Webhook", save: hook == nil ? "Create" : "Save", canSave: canSave, isSaving: isSaving, problem: problem, close: { close(false) }, action: save) {
            Section {
                if hook == nil { field("Name", "name", prompt: "github-push") }
                field("Description", "description", prompt: "What this webhook does (optional)")
                field("Events", "events", prompt: "Comma-separated, empty for all")
            }
            Section {
                DeliveryField(app: app, id: "webhook-delivery", to: $deliverTo, channels: $channels, problem: problems["deliverTo"] ?? problems["slackChannelIds"])
                // Only a message is sent, so it needs a place to go.
                if deliverTo != .none { NamedToggle(id: "webhook-deliver-only", title: "Deliver only", note: "Sends the text below without running the agent.", isOn: $deliverOnly) }
                if !sendsOnly { field("Wait for more (seconds)", "coalesceSeconds", prompt: "Off", note: "Events that arrive within this time go to the agent together.") }
                TextArea(id: "webhook-prompt", title: sendsOnly ? "Message" : "What to do", text: binding("prompt"), prompt: sendsOnly ? "Alert: {status}" : "Instructions for the agent (optional)",
                         note: "{field.path} is replaced with that part of the event, and {__raw__} with all of it.", problem: problems["prompt"])
            }
            Section("Who may call it") {
                NamedPicker(id: "webhook-auth", title: "Check", selection: Binding { auth } set: { values["authType"] = $0 },
                            choices: [("token", "Token in a header"), ("hmac", "Signature of the body (HMAC)"), ("none", "Nothing")])
                if auth == "none" {
                    Label("Anyone who knows the address can start the agent.", systemImage: "exclamationmark.triangle").foregroundStyle(theme.warn.color)
                } else { sender }
            }
        }
    }

    /// How the sender proves who it is.
    @ViewBuilder private var sender: some View {
        let signs = auth == "hmac"
        field("Header", "authHeader", prompt: signs ? "X-Hub-Signature-256" : "Authorization", note: "The header that has the \(signs ? "signature" : "token"). Required.")
        field("Prefix", "authPrefix", prompt: signs ? "sha256=" : "Bearer", note: "The text before the \(signs ? "signature" : "token"), if there is one.")
        SecureField("Secret", text: binding("secret"), prompt: Text(hook?.hasSecret == true ? "Empty keeps the current one" : "Paste the sender’s secret"))
            .control("webhook-secret", "Secret", value: values["secret"]?.isEmpty == false ? "filled" : "", fill: { values["secret"] = $0 })
        if let text = problems["secret"] { Text(text).font(.callout).foregroundStyle(theme.err.color).control("problem:secret", text) }
        if signs {
            NamedPicker(id: "webhook-algorithm", title: "Algorithm", selection: Binding { values["authAlgorithm"] ?? "sha256" } set: { values["authAlgorithm"] = $0 },
                        choices: [("sha256", "SHA-256"), ("sha1", "SHA-1"), ("sha512", "SHA-512")])
            NamedPicker(id: "webhook-encoding", title: "Encoding", selection: Binding { values["authEncoding"] ?? "hex" } set: { values["authEncoding"] = $0 }, choices: [("hex", "Hex"), ("base64", "Base64")])
            field("Signed address", "authSignedUrl", prompt: "https://…/agents/webhooks/name", note: "Only for a sender that signs the body followed by the address: the exact address it was given.")
        }
    }

    private func binding(_ key: String) -> Binding<String> { Binding { values[key] ?? "" } set: { values[key] = $0 } }

    private func field(_ title: String, _ key: String, prompt: String, note: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            TextField(title, text: binding(key), prompt: Text(prompt)).control("webhook-" + key, title, value: values[key] ?? "", fill: { values[key] = $0 })
            if let problem = problems[key] {
                Text(problem).font(.callout).foregroundStyle(theme.err.color).control("problem:" + key, problem)
            } else if let note { Text(note).font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true) }
        }
    }

    /// The runtime refuses a check without a header or a secret.
    private var canSave: Bool {
        func has(_ key: String) -> Bool { values[key]?.contains { !$0.isWhitespace } == true }
        return (hook != nil || has("name")) && (auth == "none" || has("authHeader") && (has("secret") || hook?.hasSecret == true))
    }
    private var sendsOnly: Bool { deliverOnly && deliverTo != .none }

    init(app: AppModel, hook: WebhookSubscription?, close: @escaping (_ saved: Bool) -> Void) {
        (self.app, self.hook, self.close) = (app, hook, close)
        guard let hook else { return }
        _deliverTo = State(initialValue: hook.deliverTo)
        _deliverOnly = State(initialValue: hook.deliverOnly)
        _channels = State(initialValue: hook.slackChannelIds)
        _values = State(initialValue: ["description": hook.description ?? "", "events": hook.events ?? "", "prompt": hook.prompt ?? "", "coalesceSeconds": hook.coalesceSeconds.map(String.init) ?? "",
                  "authType": hook.authType, "authHeader": hook.authHeader ?? "", "authPrefix": hook.authPrefix ?? "", "authAlgorithm": hook.authAlgorithm, "authEncoding": hook.authEncoding,
                  "authSignedUrl": hook.authSignedUrl ?? ""])
    }

    private func save() {
        (problems, problem) = ([:], nil)
        let wait = values["coalesceSeconds"]?.trimmed ?? ""
        guard sendsOnly || wait.isEmpty || Int(wait) != nil else { return problems["coalesceSeconds"] = "Enter a whole number of seconds, or nothing." }
        isSaving = true
        // An empty text clears what the runtime has.
        func text(_ key: String) -> JSONValue { .string(values[key]?.trimmed ?? "") }
        var body: [String: JSONValue] = [
            "description": text("description"), "events": text("events"), "prompt": text("prompt"), "deliverTo": .string(deliverTo.rawValue), "deliverOnly": .bool(sendsOnly),
            "slackChannelIds": (deliverTo == .slack ? channels : []).json, "coalesceSeconds": sendsOnly ? .null : Double(wait).map(JSONValue.number) ?? .null, "authType": .string(auth),
        ]
        if hook == nil { body["name"] = text("name") }
        if auth != "none" {
            body["authHeader"] = text("authHeader")
            // A space at the end of a prefix counts.
            body["authPrefix"] = values["authPrefix"].flatMap(\.nonEmpty).map(JSONValue.string) ?? .null
            if auth == "hmac" {
                body["authAlgorithm"] = .string(values["authAlgorithm"] ?? "sha256")
                body["authEncoding"] = .string(values["authEncoding"] ?? "hex")
                body["authSignedUrl"] = text("authSignedUrl")
            }
            if let secret = values["secret"], !secret.isEmpty { body["secret"] = .string(secret) }
        }
        Task { [body] in
            do {
                if let hook { _ = try await app.chat.client.updateWebhook(hook.id, .object(body)) } else { _ = try await app.chat.client.createWebhook(.object(body)) }
                close(true)
            } catch let error as RuntimeError where !error.fieldErrors.isEmpty {
                problems = error.fieldErrors
            } catch { problem = error.localizedDescription }
            isSaving = false
        }
    }
}
