import PrismUI
import SwiftUI

/// The parts of the Settings window, and a field that searches every setting.
struct SettingsSidebar: View {
    @Bindable var model: SettingsModel
    @Environment(\.theme) private var theme

    var body: some View {
        List(selection: Binding { model.pane } set: { if let pane = $0 { model.pane = pane } }) {
            section("App", SettingsPane.app)
            section("Agent", SettingsPane.agent)
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .safeAreaInset(edge: .top, spacing: 0) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").foregroundStyle(theme.secondary.color)
                TextField("Search", text: $model.query).textFieldStyle(.plain)
                    .onSubmit(openFirst)
                    .control("settings-search", "Search settings", value: model.query, fill: { model.query = $0 }, press: openFirst)
            }
            .padding(.horizontal, 10)
            .frame(height: 30)
            .background(theme.selected.color.opacity(0.6), in: .capsule)
            .padding(.horizontal, 12)
            .padding(.bottom, 6)
        }
    }

    @ViewBuilder private func section(_ title: String, _ panes: [SettingsPane]) -> some View {
        let shown = panes.compactMap { pane in pane.matches(model.query).map { (pane, $0) } }
        if !shown.isEmpty {
            Section(title) {
                ForEach(shown, id: \.0) { pane, found in
                    Label {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(pane.title).fontWeight(.regular)
                            if !found.isEmpty { Text(found.joined(separator: ", ")).font(.caption).foregroundStyle(theme.secondary.color).lineLimit(2) }
                        }
                    } icon: { Image(systemName: pane.symbol).foregroundStyle(theme.secondary.color) }
                        .tag(pane)
                        .control("pane:" + pane.id, pane.title, value: pane == model.pane ? "selected" : nil, press: { model.pane = pane })
                }
            }
        }
    }

    private func openFirst() {
        if let pane = SettingsPane.allCases.first(where: { $0.matches(model.query) != nil }) { model.pane = pane }
    }
}
