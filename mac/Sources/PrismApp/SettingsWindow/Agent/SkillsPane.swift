import PrismRuntime
import PrismUI
import SwiftUI

struct SkillsPane: View {
    private struct Installed: Sendable { let skills: [Skill]; let plugins: [Plugin] }

    let app: AppModel
    @State private var remote: Remote<Installed>
    @Environment(\.theme) private var theme

    init(app: AppModel) {
        self.app = app
        let client = app.chat.client
        _remote = State(initialValue: Remote { Installed(skills: try await client.skills(), plugins: try await client.plugins()) })
    }

    var body: some View {
        Form {
            RemoteView(remote: remote) { value in
                Section("Skills") {
                    if value.skills.isEmpty { Text("No skills installed. Put one in the runtime’s skills folder, or ask the agent to install it.").foregroundStyle(theme.secondary.color) }
                    ForEach(value.skills) { skill in
                        LabeledContent {
                            PressButton("run-skill:" + skill.name, "Run") { run(skill.name) }
                        } label: { SettingLabel(title: skill.name, note: skill.description) }
                    }
                }
                Section("Plugins") {
                    if value.plugins.isEmpty { Text("No plugins installed.").foregroundStyle(theme.secondary.color) }
                    ForEach(value.plugins) { plugin in row(plugin) }
                }
            }
        }
    }

    private func row(_ plugin: Plugin) -> some View {
        let parts = [("Skills", plugin.skills), ("MCP servers", plugin.mcpServers), ("Hooks", plugin.hooks ?? [])].filter { !$0.1.isEmpty }
        return VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(plugin.displayName ?? plugin.name).fontWeight(.medium)
                if let version = plugin.version { Text(version).foregroundStyle(theme.secondary.color) }
            }
            if let text = plugin.description { Text(text).foregroundStyle(theme.secondary.color) }
            ForEach(parts, id: \.0) { title, names in Text("\(title): \(names.formatted())").font(.callout) }
            ForEach(plugin.diagnostics, id: \.self) { Label($0, systemImage: "exclamationmark.triangle").font(.callout).foregroundStyle(theme.warn.color) }
        }
        .control("plugin:" + plugin.id, plugin.name)
    }

    private func run(_ name: String) {
        let window = app.currentWindow ?? app.openWindow()
        window.present()
        window.model.runCommand("/skills run \(name)")
    }
}
