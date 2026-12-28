import PrismUI
import SwiftUI

/// A button that asks before it does something that can't be undone. A test presses the button, then `confirm`.
struct ConfirmButton: View {
    let id: String
    let title: String
    let question: String
    var note = ""
    /// Shows this instead of the title.
    var symbol: String?
    let action: () -> Void
    @State private var isAsking = false

    var body: some View {
        if isAsking {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(question).fontWeight(.medium)
                    if !note.isEmpty { Text(note).font(.callout).foregroundStyle(.secondary) }
                }
                PressButton("cancel", "Cancel") { isAsking = false }
                PressButton("confirm", title, role: .destructive) {
                    isAsking = false
                    action()
                }
            }
        } else if let symbol {
            RowButton(id: id, title: title, symbol: symbol) { isAsking = true }
        } else {
            PressButton(id, title + "…", role: .destructive) { isAsking = true }
        }
    }
}
