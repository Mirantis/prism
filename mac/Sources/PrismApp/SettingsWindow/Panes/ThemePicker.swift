import PrismUI
import SwiftUI

/// The themes for the light or the dark appearance, each shown in its own colors.
struct ThemePicker: View {
    let app: AppModel
    let isLight: Bool
    @Environment(\.theme) private var theme

    private var setting: Setting<String> { isLight ? Settings.lightTheme : Settings.darkTheme }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(isLight ? "Light theme" : "Dark theme")
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 104), spacing: 10)], spacing: 10) {
                ForEach(app.catalog.themes(light: isLight), id: \.slug) { choice($0) }
            }
        }
        .padding(.vertical, 4)
    }

    private func choice(_ item: Theme) -> some View {
        let isChosen = item.slug == app.themeInUse(light: isLight).slug
        return PressButton("theme:" + item.slug, item.name, value: isChosen ? "selected" : nil) { app.settings[setting] = item.slug } content: {
            VStack(spacing: 5) {
                ThemeSwatch(theme: item)
                    .overlay { RoundedRectangle(cornerRadius: 8).stroke(isChosen ? theme.accent.color : theme.border.color, lineWidth: isChosen ? 2.5 : 1) }
                Text(item.name).font(.caption).lineLimit(1).foregroundStyle(isChosen ? theme.strong.color : theme.secondary.color)
            }
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }
}

/// A small picture of a conversation in a theme.
struct ThemeSwatch: View {
    let theme: Theme

    var body: some View {
        HStack(spacing: 0) {
            theme.sidebar.color.frame(width: 24)
            VStack(alignment: .leading, spacing: 5) {
                Capsule().fill(theme.fill.color).frame(width: 34, height: 8).frame(maxWidth: .infinity, alignment: .trailing)
                Capsule().fill(theme.body.color).frame(width: 52, height: 4)
                Capsule().fill(theme.secondary.color).frame(width: 40, height: 4)
                HStack(spacing: 3) { ForEach(Array(theme.chart.prefix(4).enumerated()), id: \.offset) { Circle().fill($0.element.color).frame(width: 7, height: 7) } }
            }
            .padding(8)
            .background(theme.background.color)
        }
        .frame(height: 58)
        .clipShape(.rect(cornerRadius: 8))
    }
}

/// The theme files that the app can't use, with the reason.
struct ThemeProblems: View {
    let problems: [String: String]
    @Environment(\.theme) private var theme

    var body: some View {
        ForEach(problems.sorted { $0.key < $1.key }, id: \.key) { name, reason in
            Label("\(name): \(reason)", systemImage: "exclamationmark.triangle").foregroundStyle(theme.warn.color)
        }
    }
}
