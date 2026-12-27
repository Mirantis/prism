import PrismUI
import SwiftUI

/// A form in a sheet, with its buttons at the end.
struct EditorSheet<Content: View>: View {
    let title: String
    let save: String
    let canSave: Bool
    let isSaving: Bool
    let problem: String?
    let close: () -> Void
    let action: () -> Void
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            Text(title).font(.title3.weight(.semibold)).foregroundStyle(theme.strong.color).frame(maxWidth: .infinity, alignment: .leading).padding([.horizontal, .top], 22)
            Form { content }.formStyle(.grouped).scrollContentBackground(.hidden)
            HStack {
                if let problem { Text(problem).foregroundStyle(theme.err.color).control("editor-problem", problem) }
                Spacer()
                PressButton("editor-cancel", "Cancel", action: close).keyboardShortcut(.cancelAction)
                PressButton("editor-save", save, action: action).keyboardShortcut(.defaultAction).disabled(!canSave || isSaving)
            }
            .padding(18)
        }
        .frame(width: 560)
        .frame(minHeight: 380, maxHeight: 640)
        .fixedSize(horizontal: false, vertical: true)
    }
}
