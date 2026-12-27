import PrismUI
import SwiftUI

/// The background of a part that lies over the transcript: glass, or solid when the person chose that.
private struct Surface: ViewModifier {
    let cornerRadius: CGFloat
    let app: AppModel
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        if app.settings[Settings.interfaceStyle] == .solid || reduceTransparency {
            content
                .background(theme.card.color, in: .rect(cornerRadius: cornerRadius))
                .overlay { RoundedRectangle(cornerRadius: cornerRadius).stroke(theme.border.color) }
        } else {
            content
                .background(theme.card.color.opacity(app.settings[Settings.tintInterface] ? 0.78 : 0.3), in: .rect(cornerRadius: cornerRadius))
                .glassEffect(.regular, in: .rect(cornerRadius: cornerRadius))
        }
    }
}

extension View {
    func surface(cornerRadius: CGFloat, app: AppModel) -> some View { modifier(Surface(cornerRadius: cornerRadius, app: app)) }
}
