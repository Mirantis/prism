import PrismRuntime
import PrismUI
import SwiftUI

/// One extension: what it adds, what it may use, and the controls to turn it on or remove it.
struct ExtensionSection: View {
    let app: AppModel
    let item: Extension
    let remote: Remote<[Extension]>
    @State private var isReviewing = false
    @Environment(\.theme) private var theme

    var body: some View {
        Section {
            NamedToggle(id: "extension:" + item.id, title: "\(item.name) \(item.version)", note: [item.description, "\(item.author) · \(item.license)"].compactMap { $0 }.joined(separator: "\n"),
                        isOn: Binding { item.enabled } set: { on in if on { isReviewing = true } else { turnOff() } })
            if isReviewing { review }
            if let error = item.error { Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(item.status == "failed" ? theme.err.color : theme.warn.color) }
            ExtensionFacts(item: item)
            if item.enabled {
                ForEach(item.pages, id: \.name) { page in
                    LabeledContent(page.title) {
                        PressButton("open-page:" + page.name, "Open") {
                            let window = app.currentWindow ?? app.openWindow()
                            window.model.page = .extensionPage(id: item.id, page: page.name)
                            window.present()
                        }
                    }
                }
            }
            HStack {
                if let source = item.source.flatMap(URL.init(string:)) { Link("Source", destination: source).foregroundStyle(theme.accent.color) }
                Spacer()
                if item.development { Text("A development extension. Remove its file from the runtime to uninstall it.").foregroundStyle(theme.secondary.color) } else {
                    ConfirmButton(id: "uninstall:" + item.id, title: "Uninstall", question: "Uninstall \(item.name)?", note: "The agent loses everything it adds.") {
                        remote.change {
                            try await app.chat.client.uninstallExtension(item.id)
                            await app.chat.loadCommands()
                        }
                    }
                }
            }
        }
    }

    /// What the extension asks for. It shows before each time the extension is turned on.
    private var review: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("\(item.name) asks for:").fontWeight(.medium)
            if item.hosts.isEmpty, item.env.isEmpty { Text("No network access and no variables.") }
            ForEach(item.hosts, id: \.self) { Label($0, systemImage: "network") }
            ForEach(item.env, id: \.name) { variable in
                Label(variable.name + (variable.set ? "" : " (not set)"), systemImage: "key").foregroundStyle(variable.set ? theme.body.color : theme.warn.color)
            }
            HStack {
                PressButton("cancel-extension", "Cancel") { isReviewing = false }
                PressButton("allow-extension", "Turn On") {
                    isReviewing = false
                    remote.change {
                        do { _ = try await app.chat.client.enableExtension(item.id, access: item.access) } catch let error as RuntimeError where error.isConflict {
                            throw RuntimeError(message: "What this extension asks for changed. Look at it again.")
                        }
                        await app.chat.loadCommands()
                    }
                }
            }
        }
        .control("extension-review", "\(item.name) asks for")
    }

    private func turnOff() {
        remote.change {
            _ = try await app.chat.client.disableExtension(item.id)
            await app.chat.loadCommands()
        }
    }
}
