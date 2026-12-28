import AppKit
import PrismRuntime
import PrismUI
import SwiftUI
import UniformTypeIdentifiers

struct ExtensionsPane: View {
    let app: AppModel
    @State private var remote: Remote<[Extension]>
    @State private var address = ""
    @State private var isTarget = false
    @Environment(\.theme) private var theme

    init(app: AppModel) {
        self.app = app
        _remote = State(initialValue: Remote { try await app.chat.client.extensions() })
    }

    var body: some View {
        Form {
            Section {
                HStack {
                    TextField("Address", text: $address, prompt: Text("https://example.com/extension.wasm")).labelsHidden().onSubmit(installFromAddress)
                        .control("extension-address", "Address", value: address, fill: { address = $0 })
                    PressButton("install-address", "Install", action: installFromAddress).disabled(!address.hasPrefix("https://"))
                }
                LabeledContent("A file on this Mac") { PressButton("install-file", "Choose File…", action: choose) }
                    .control("extension-file", "A file on this Mac", fill: { install([URL(filePath: $0)]) })
            } header: { Text("Install") } footer: {
                Text("You can also drop a .wasm file here. Prism turns a new extension on and allows the network access and variables it asks for, so install only what you trust.").foregroundStyle(theme.secondary.color)
            }
            RemoteView(remote: remote) { list in
                if list.isEmpty { Text("No extensions installed.").foregroundStyle(theme.secondary.color) }
                ForEach(list) { ExtensionSection(app: app, item: $0, remote: remote) }
            }
        }
        .overlay { if isTarget { RoundedRectangle(cornerRadius: 12).stroke(theme.accent.color, lineWidth: 3).padding(6) } }
        .dropDestination(for: URL.self) { files, _ in
            let extensions = files.filter { $0.pathExtension.lowercased() == "wasm" }
            if !extensions.isEmpty { install(extensions) }
            return !extensions.isEmpty
        } isTargeted: { isTarget = $0 }
    }

    /// Installs each file that works, and says which ones did not.
    private func install(_ files: [URL]) {
        remote.change {
            var failures: [String] = []
            for file in files {
                do { _ = try await app.chat.client.installExtension(try Data(contentsOf: file)) } catch {
                    failures.append((files.count > 1 ? file.lastPathComponent + ": " : "") + error.localizedDescription)
                }
            }
            await app.chat.loadCommands()
            if !failures.isEmpty { throw RuntimeError(message: failures.joined(separator: "\n")) }
        }
    }

    private func installFromAddress() {
        guard address.hasPrefix("https://"), let url = URL(string: address) else { return }
        remote.change {
            let (data, response) = try await URLSession.shared.data(from: url)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw RuntimeError(message: "The file could not be downloaded.") }
            _ = try await app.chat.client.installExtension(data)
            await app.chat.loadCommands()
            address = ""
        }
    }

    private func choose() {
        guard !app.options.isBackground else { return }
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [UTType(filenameExtension: "wasm") ?? .data]
        if panel.runModal() == .OK, let url = panel.url { install([url]) }
    }
}
