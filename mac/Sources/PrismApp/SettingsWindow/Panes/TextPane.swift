import PrismUI
import SwiftUI

struct TextPane: View {
    let app: AppModel
    @State private var link = ""
    /// Why the kind of link was not added.
    @State private var problem: String?
    @Environment(\.theme) private var theme

    var body: some View {
        let store = app.settings
        Form {
            Section("Messages") {
                FontPicker(id: "setting:messageFont", title: "Font", isCode: false, family: store.binding(Settings.messageFont))
                SettingSlider(store, Settings.messageSize, "Size", 10...28, step: 0.5, format: points)
                SettingSlider(store, Settings.lineHeight, "Line height", 1...2, step: 0.02) { $0.formatted(.number.precision(.fractionLength(2))) }
            }
            Section("Code") {
                FontPicker(id: "setting:codeFont", title: "Font", isCode: true, family: store.binding(Settings.codeFont))
                SettingSlider(store, Settings.codeSize, "Size", 9...26, step: 0.5, format: points)
                SettingToggle(store, Settings.ligatures, "Ligatures")
            }
            Section("Selection and links") {
                SettingToggle(store, Settings.copyOnSelect, "Copy text when you select it")
                SettingPicker(store, Settings.appLinks, "Links that open other apps", note: "Web links always open in your browser.")
                if store[Settings.appLinks] == .ask { trusted }
            }
        }
    }

    private func points(_ size: Double) -> String { size.formatted(.number.precision(.fractionLength(0...1))) + " pt" }

    @ViewBuilder private var trusted: some View {
        let links = app.settings[Settings.trustedLinks]
        ForEach(links, id: \.self) { item in
            LabeledContent(item) {
                PressButton("remove-link:" + item, "Remove", symbol: "minus.circle") { app.settings[Settings.trustedLinks].removeAll { $0 == item } }.buttonStyle(.borderless)
            }
        }
        HStack {
            TextField("Always open links of the kind", text: $link, prompt: Text("obsidian:")).onSubmit(add)
                .control("trusted-link", "Trusted link", value: link, fill: { link = $0 })
            PressButton("add-link", "Add", action: add).disabled(link.isEmpty)
        }
        if let problem { Text(problem).foregroundStyle(theme.err.color).control("link-problem", problem) }
    }

    private func add() {
        // The part of a link before its first colon says which app opens it.
        let next = String(link.trimmingCharacters(in: .whitespaces).lowercased().prefix { $0 != ":" })
        problem = LinkOpener.refused.contains(next) ? "Links of the kind “\(next)” never open from a conversation." : nil
        guard problem == nil, !next.isEmpty, !app.settings[Settings.trustedLinks].contains(next) else { return }
        app.settings[Settings.trustedLinks].append(next)
        link = ""
    }
}
