import PrismUI
import SwiftUI

struct KeyboardPane: View {
    let app: AppModel
    @Environment(\.theme) private var theme

    var body: some View {
        let store = app.settings
        let used = Dictionary(grouping: AppCommand.all.compactMap { command in command.shortcut(in: store).map { ($0, command.title) } }, by: \.0).mapValues { $0.map(\.1) }
        Form {
            Section { SettingPicker(store, Settings.sendWith, "Send a message with", note: "The other one adds a line.") }
            ForEach(AppCommand.Menu.allCases, id: \.self) { menu in
                let commands = AppCommand.all.filter { $0.menu == menu }
                if !commands.isEmpty {
                    Section(menu.rawValue) { ForEach(commands) { row($0, used) } }
                }
            }
            if !store[Settings.shortcuts].isEmpty {
                Section { PressButton("reset-shortcuts", "Reset All Shortcuts") { store[Settings.shortcuts] = [:] } }
            }
        }
    }

    private func row(_ command: AppCommand, _ used: [Shortcut: [String]]) -> some View {
        let shortcut = command.shortcut(in: app.settings)
        let conflicts = shortcut.flatMap { used[$0] }?.filter { $0 != command.title } ?? []
        return LabeledContent {
            HStack(spacing: 6) {
                if app.settings[Settings.shortcuts][command.id] != nil {
                    PressButton("reset-shortcut:" + command.id, "Reset", symbol: "arrow.uturn.backward") { app.settings[Settings.shortcuts][command.id] = nil }.buttonStyle(.borderless)
                }
                ShortcutField(id: "shortcut:" + command.id, shortcut: shortcut) { next in
                    app.settings[Settings.shortcuts][command.id] = next == command.shortcut ? nil : next?.text ?? ""
                }
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(command.title)
                if !conflicts.isEmpty { Text("Also used by \(conflicts.formatted())").font(.callout).foregroundStyle(theme.warn.color) }
            }
        }
    }
}
