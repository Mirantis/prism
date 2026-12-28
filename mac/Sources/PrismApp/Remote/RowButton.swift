import PrismUI
import SwiftUI

/// An action of a row, shown as a symbol. Its title shows under the pointer and is read aloud.
struct RowButton: View {
    let id: String
    let title: String
    let symbol: String
    let action: () -> Void
    @State private var isHovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        PressButton(id, title, action: action) {
            Image(systemName: symbol).foregroundStyle(isHovered ? theme.strong.color : theme.secondary.color)
                .frame(width: 28, height: 28)
                .background(isHovered ? theme.selected.color : .clear, in: .rect(cornerRadius: 7))
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .help(title)
    }
}
