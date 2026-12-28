import AppKit
import PrismRuntime
import PrismUI
import SwiftUI
import UniformTypeIdentifiers

struct RuntimePane: View {
    let app: AppModel
    @State private var update: Remote<RuntimeUpdate>
    @State private var message: String?
    /// Why the text in the address field was not taken.
    @State private var refusal: String?
    @State private var restoreFile: URL?
    @Environment(\.theme) private var theme

    init(app: AppModel) {
        self.app = app
        _update = State(initialValue: Remote { try await app.chat.client.updateStatus() })
    }

    var body: some View {
        Form {
            Section {
                NamedField(id: "setting:httpUrl", title: "Address", prompt: LaunchOptions.standardAddress, value: app.settings[Settings.httpURL], save: setAddress)
                    .disabled(app.options.address != nil)
                if let problem = refusal ?? app.addressProblem { Text(problem).foregroundStyle(theme.err.color).control("address-problem", problem) }
                LabeledContent("Connection") {
                    HStack(spacing: 8) {
                        Text(connection)
                        PressButton("reconnect", "Reconnect") { Task { await app.chat.reconnect() } }
                    }
                }
                .control("runtime-connection", "Connection", value: connection)
            } footer: { Text(app.options.address == nil ? "The terminal UI uses the same address." : "PRISM_HTTP_URL sets the address for this run.").foregroundStyle(theme.secondary.color) }
            Section("Version") {
                RemoteView(remote: update) { status in
                    LabeledContent("Runtime", value: status.currentVersion.nonEmpty ?? "Development build")
                    if status.updateAvailable, let latest = status.latestVersion {
                        LabeledContent("Version \(latest) is ready") {
                            PressButton("update-runtime", status.applying ? "Updating…" : "Update") { update.change { try await app.chat.client.applyUpdate() } }.disabled(status.applying)
                        }
                    } else if !status.enabled {
                        Text(status.reason == "disabled_by_env" ? "Updates are off (DISABLE_UPDATER is set)." : "This runtime can’t update itself. Update it the way it was installed.").foregroundStyle(theme.secondary.color)
                    }
                }
            }
            Section("Backup") {
                LabeledContent { PressButton("save-backup", "Save Backup…", action: save) } label: {
                    SettingLabel(title: "Save a backup", note: "Conversations, memory, tasks and settings, in one file.")
                }
                LabeledContent {
                    if let restoreFile {
                        ConfirmButton(id: "restore", title: "Restore", question: "Replace everything with \(restoreFile.lastPathComponent)?", note: "The runtime restarts.") { restore(restoreFile) }
                    } else { PressButton("choose-backup", "Choose File…", action: choose) }
                } label: { SettingLabel(title: "Restore a backup", note: "Replaces this agent’s conversations, memory, tasks and settings.") }
                if let message { Text(message).foregroundStyle(theme.secondary.color).control("backup-message", message) }
            }
        }
    }

    private func setAddress(_ text: String) {
        let address = AppModel.url(of: text)
        refusal = text.isEmpty || address != nil ? nil : AppModel.problem(with: text)
        if refusal == nil { app.settings[Settings.httpURL] = address?.absoluteString ?? "" }
    }

    private var connection: String {
        switch app.chat.status {
        case .connected: "Connected"
        case .connecting: "Connecting…"
        case .disconnected: "Disconnected"
        case .unsupported: "Not the same chat version"
        }
    }

    private func save() {
        guard !app.options.isBackground else { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "\(app.chat.agent?.name ?? "agent").prism"
        guard panel.runModal() == .OK, let target = panel.url else { return }
        message = "Saving…"
        Task {
            do {
                try await app.chat.client.saveBackup(to: target)
                message = "Saved \(target.lastPathComponent)."
            } catch { message = error.localizedDescription }
        }
    }

    private func choose() {
        guard !app.options.isBackground else { return }
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [UTType(filenameExtension: "prism") ?? .data]
        if panel.runModal() == .OK { restoreFile = panel.url }
    }

    private func restore(_ file: URL) {
        message = "Restoring…"
        Task {
            do {
                try await app.chat.client.restoreBackup(try Data(contentsOf: file), name: file.lastPathComponent)
                message = "Restored. The runtime is restarting."
            } catch { message = error.localizedDescription }
            restoreFile = nil
        }
    }
}
