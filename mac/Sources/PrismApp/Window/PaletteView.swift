import PrismChat
import PrismRuntime
import PrismUI
import SwiftUI

/// ⌘K: finds a conversation, a command, a skill or a setting by its name.
struct PaletteView: View {
    struct Entry: Identifiable {
        let id: String
        let title: String
        var detail = ""
        let symbol: String
        var keys = ""
        let run: () -> Void
    }

    let app: AppModel
    let window: WindowModel
    @State private var text = ""
    @State private var selected = 0
    @State private var skills: [Skill] = []
    @FocusState private var isFocused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let entries = entries
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").foregroundStyle(theme.secondary.color)
                TextField("Search conversations, commands, skills and settings", text: $text)
                    .textFieldStyle(.plain)
                    .font(.system(size: 17))
                    .focused($isFocused)
                    .onSubmit { run(entries) }
                    .onKeyPress(.downArrow) { move(1, entries.count) }
                    .onKeyPress(.upArrow) { move(-1, entries.count) }
                    .onKeyPress(characters: ["j", "k", "\n", "\u{b}"]) { press in
                        guard app.settings[Settings.controlJK], press.modifiers == .control else { return .ignored }
                        return move(press.key == "j" ? 1 : -1, entries.count)
                    }
                    .control("palette-field", "Search", value: text, fill: { text = $0 }, press: { run(entries) })
            }
            .padding(16)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 1) {
                        ForEach(Array(entries.enumerated()), id: \.element.id) { index, entry in row(entry, index) }
                        if entries.isEmpty { Text("Nothing found").foregroundStyle(theme.secondary.color).padding(24) }
                    }
                    .padding(8)
                }
                .onChange(of: selected) { if entries.indices.contains(selected) { proxy.scrollTo(entries[selected].id) } }
            }
        }
        .frame(width: 560, height: 400)
        .onAppear { isFocused = true }
        .task { skills = (try? await app.chat.client.skills(thread: window.thread)) ?? [] }
        .onChange(of: text) { selected = 0 }
        .onExitCommand { window.panel = nil }
    }

    private func row(_ entry: Entry, _ index: Int) -> some View {
        PressButton("palette:" + entry.id, entry.title) { close(entry.run) } content: {
            HStack(spacing: 10) {
                Image(systemName: entry.symbol.isEmpty ? "circle.dotted" : entry.symbol).frame(width: 20).foregroundStyle(theme.secondary.color)
                Text(entry.title).lineLimit(1)
                Spacer(minLength: 12)
                Text(entry.keys.isEmpty ? entry.detail : entry.keys).font(.callout).foregroundStyle(theme.secondary.color)
            }
            .padding(.horizontal, 10)
            .frame(height: 34)
            .background(index == selected ? theme.selected.color : .clear, in: .rect(cornerRadius: 8))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { if $0 { selected = index } }
    }

    private var entries: [Entry] {
        let words = text.lowercased().split(separator: " ")
        func matches(_ title: String) -> Bool { words.allSatisfy { title.lowercased().contains($0) } }
        let context = AppCommand.context(app)
        let commands = AppCommand.all.filter { $0.id != "palette" && matches($0.title) && $0.isEnabled(context) }.map { command in
            Entry(id: command.id, title: command.title, symbol: command.symbol, keys: command.shortcut(in: app.settings)?.symbols ?? "") { command.run(context) }
        }
        let threads = app.chat.threads.filter { matches($0.displayName) }.sorted { $0.updatedAt > $1.updatedAt }.prefix(words.isEmpty ? 6 : 30).map { thread in
            Entry(id: "thread:" + thread.id, title: thread.displayName, detail: thread.updatedAt.formatted(.relative(presentation: .named)), symbol: "bubble.left") { window.open(thread: thread.id) }
        }
        guard !words.isEmpty else { return threads + commands }
        let skills = skills.filter { matches($0.name) }.map { skill in
            Entry(id: "skill:" + skill.name, title: skill.name, detail: "Run skill", symbol: "wand.and.stars") {
                window.page = .chat
                window.runCommand("/skills run \(skill.name)")
            }
        }
        let panes = SettingsPane.allCases.compactMap { pane in
            pane.matches(text.trimmingCharacters(in: .whitespaces)).map { found in
                Entry(id: "settings:" + pane.id, title: found.first ?? pane.title, detail: found.isEmpty ? "Settings" : "Settings, \(pane.title)", symbol: pane.symbol) { SettingsWindowController.show(app, pane: pane) }
            }
        }
        return threads + commands + skills + panes
    }

    private func move(_ step: Int, _ count: Int) -> KeyPress.Result {
        if count > 0 { selected = (selected + step + count) % count }
        return .handled
    }

    private func run(_ entries: [Entry]) { if entries.indices.contains(selected) { close(entries[selected].run) } }

    private func close(_ run: () -> Void) {
        window.panel = nil
        run()
    }
}
