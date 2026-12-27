import PrismRuntime
import PrismUI
import SwiftUI

struct ModelsPane: View {
    private struct Models: Sendable {
        let chat: ModelInfo
        let heartbeat: ModelOverride
        let task: ModelOverride
        let selection: ModelSelection
        let provider: ProviderStatus?
    }

    let app: AppModel
    @State private var models: Remote<Models>
    @State private var chatGPT: Remote<ChatGPTSignIn>
    @State private var wantsAuto = false
    @Environment(\.theme) private var theme

    init(app: AppModel) {
        self.app = app
        let client = app.chat.client
        _chatGPT = State(initialValue: Remote { try await client.chatGPTStatus() })
        _models = State(initialValue: Remote {
            async let chat = client.model()
            async let heartbeat = client.modelOverride("heartbeat")
            async let task = client.modelOverride("cron")
            async let selection = client.modelSelection()
            async let provider = try? client.provider()
            return Models(chat: try await chat, heartbeat: try await heartbeat, task: try await task, selection: try await selection, provider: await provider)
        })
    }

    var body: some View {
        Form {
            RemoteView(remote: models) { value in
                if let provider = value.provider {
                    Section {
                        LabeledContent("Provider", value: provider.provider)
                        if !provider.missingSettings.isEmpty {
                            Label("Set \(provider.missingSettings.formatted()) in the runtime’s environment.", systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color)
                        }
                    }
                }
                selection(value)
            }
            ChatGPTSection(app: app, status: chatGPT)
        }
        .task {
            await chatGPT.load()
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(2))
                if chatGPT.value?.signInPending == true { await chatGPT.load() }
            }
        }
    }

    @ViewBuilder private func selection(_ value: Models) -> some View {
        let client = app.chat.client
        let isAuto = value.selection.mode.effective == "auto"
        let showsAuto = isAuto || wantsAuto
        Section {
            NamedPicker(id: "model-mode", title: "Model selection", selection: Binding { showsAuto } set: { choose($0, value) }, choices: [(false, "Fixed"), (true, "Auto")])
                .pickerStyle(.segmented)
        } footer: {
            Text(showsAuto ? "Each turn runs on the smallest model below that suits the request." : "Every turn runs on the same model. Heartbeats and tasks can use their own.").foregroundStyle(theme.secondary.color)
        }
        Section {
            if showsAuto {
                tier("small", "Small", "Quick answers, lookups and simple changes.", value)
                tier("medium", "Medium (optional)", "Moderate work on one topic. Leave empty to use small and large only.", value)
                tier("large", "Large", "Multi-step work, code, planning, and anything unclear.", value)
                if !isAuto { Text("Set a small and a large model to turn Auto on.").foregroundStyle(theme.secondary.color) }
            } else {
                NamedField(id: "model:chat", title: "Chat", value: value.chat.model) { next in models.change { _ = try await client.setModel(next.nonEmpty) } }
                NamedField(id: "model:heartbeat", title: "Heartbeats", prompt: "Same as chat", value: value.heartbeat.model ?? "") { next in
                    models.change { _ = try await client.setModelOverride("heartbeat", next.nonEmpty) }
                }
                NamedField(id: "model:cron", title: "Tasks", prompt: "Same as chat", value: value.task.model ?? "") { next in
                    models.change { _ = try await client.setModelOverride("cron", next.nonEmpty) }
                }
            }
        }
    }

    private func tier(_ key: String, _ title: String, _ note: String, _ value: Models) -> some View {
        let choice = value.selection.tiers[key]
        return NamedField(id: "model:" + key, title: title, note: note, prompt: choice?.effective.map { "\($0) (deployment default)" } ?? "Model ID", value: choice?.override ?? "") { next in
            models.change {
                let saved = try await app.chat.client.setModelSelection(key, next.nonEmpty)
                if wantsAuto, Self.isReady(saved) {
                    _ = try await app.chat.client.setModelSelection("mode", "auto")
                    wantsAuto = false
                }
            }
        }
    }

    private static func isReady(_ selection: ModelSelection) -> Bool { ["small", "large"].allSatisfy { selection.tiers[$0]?.effective != nil } }

    private func choose(_ auto: Bool, _ value: Models) {
        wantsAuto = auto && !Self.isReady(value.selection)
        guard !wantsAuto else { return }
        models.change { _ = try await app.chat.client.setModelSelection("mode", auto ? "auto" : "fixed") }
    }
}
