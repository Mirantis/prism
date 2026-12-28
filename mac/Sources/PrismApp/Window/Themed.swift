import PrismUI
import SwiftUI

/// Gives a SwiftUI view the app's theme and tint, and draws it again when they change.
struct Themed<Content: View>: View {
    let app: AppModel
    @ViewBuilder let content: () -> Content
    @Environment(\.controlActiveState) private var controlState

    var body: some View {
        let theme = app.theme
        content()
            .environment(\.theme, theme)
            .environment(app)
            .tint(theme.accent.color)
            .foregroundStyle(theme.body.color)
            .environment(\.colorScheme, theme.isLight ? .light : .dark)
            .environment(\.controlActiveState, isActive)
            .transaction { if app.settings[Settings.animation] == .off || app.options.isBackground { $0.disablesAnimations = true } }
    }

    /// Controls of a window behind another keep their colours when the person wants that. A background run draws
    /// them as in the front window, so its pictures show what people see.
    private var isActive: ControlActiveState {
        app.options.isBackground || app.settings[Settings.inactiveWindow] == .unchanged ? .key : controlState
    }
}

extension AnimationStyle {
    var curve: Animation? {
        switch self {
        case .snappy: .snappy(duration: 0.22)
        case .natural: .smooth(duration: 0.4)
        case .off: nil
        }
    }
}
