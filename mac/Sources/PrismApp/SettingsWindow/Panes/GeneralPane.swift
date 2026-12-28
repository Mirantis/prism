import AppKit
import PrismUI
import ServiceManagement
import SwiftUI

struct GeneralPane: View {
    let app: AppModel
    @State private var opensAtLogin = false
    @State private var loginProblem: String?
    @Environment(\.theme) private var theme

    var body: some View {
        let store = app.settings
        Form {
            Section {
                NamedToggle(id: "open-at-login", title: "Open at login", isOn: Binding { opensAtLogin } set: { setLogin($0) })
                    .disabled(app.options.isBackground)
                if let loginProblem { Text(loginProblem).foregroundStyle(theme.err.color) }
                SettingToggle(store, Settings.showWindowAtLaunch, "Show a window when Prism opens")
                SettingPicker(store, Settings.presence, "Show Prism in")
            }
            Section("Updates") {
                SettingToggle(store, Settings.checkForUpdates, "Check for updates")
                SettingToggle(store, Settings.downloadUpdates, "Download updates in the background").disabled(!store[Settings.checkForUpdates])
                LabeledContent {
                    PressButton("check-for-updates", app.updates.updater.state == .checking ? "Checking…" : "Check Now") { app.updates.updater.check() }
                        .disabled(!app.updates.updater.canCheck || app.updates.updater.state == .checking)
                } label: { SettingLabel(title: "Version \(AppModel.version)", note: updateNote).control("version", updateNote, value: AppModel.version) }
            }
            Section("New conversations") {
                LabeledContent {
                    HStack {
                        if !store[Settings.defaultFolder].isEmpty {
                            PressButton("clear-default-folder", "Clear", symbol: "xmark.circle.fill") { store[Settings.defaultFolder] = "" }.buttonStyle(.borderless)
                        }
                        PressButton("choose-default-folder", "Choose…", action: chooseFolder)
                    }
                } label: {
                    SettingLabel(title: "Default folder", note: store[Settings.defaultFolder].isEmpty ? "The agent’s own folder" : (store[Settings.defaultFolder] as NSString).abbreviatingWithTildeInPath)
                }
                .disabled(!app.isRuntimeLocal)
                .control("setting:defaultFolder", "Default folder", value: store[Settings.defaultFolder], fill: { store[Settings.defaultFolder] = $0 })
            }
        }
        .onAppear { opensAtLogin = !app.options.isBackground && SMAppService.mainApp.status == .enabled }
    }

    private var updateNote: String {
        switch app.updates.updater.state {
        case .current: "This is the newest version."
        case .available(let version), .downloading(let version, _): "Version \(version) is available."
        case .ready(let version): "Version \(version) installs when you quit."
        case .failed(let reason): reason
        case .none, .checking: app.updates.updater.canCheck ? "" : "This build does not update itself."
        }
    }

    private func setLogin(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            loginProblem = nil
        } catch { loginProblem = error.localizedDescription }
        opensAtLogin = SMAppService.mainApp.status == .enabled
    }

    private func chooseFolder() {
        guard !app.options.isBackground else { return }
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        if panel.runModal() == .OK, let url = panel.url { app.settings[Settings.defaultFolder] = url.path(percentEncoded: false) }
    }
}
