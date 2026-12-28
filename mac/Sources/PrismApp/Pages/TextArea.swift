import PrismUI
import SwiftUI

/// A field for several lines, with a title over it and what is wrong or useful under it.
struct TextArea: View {
    let id: String
    let title: String
    @Binding var text: String
    var prompt = ""
    var note: String?
    var problem: String?
    var height = 96.0
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
            TextEditor(text: $text).font(.body).frame(height: height).scrollContentBackground(.hidden).padding(6)
                .background(alignment: .topLeading) { if text.isEmpty { Text(prompt).foregroundStyle(theme.faint.color).padding(.horizontal, 11).padding(.vertical, 6).allowsHitTesting(false) } }
                .background(theme.background.color, in: .rect(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).stroke(problem == nil ? theme.border.color : theme.err.color) }
                .accessibilityLabel(title)
                .control(id, title, value: text, fill: { text = $0 })
            if let problem {
                Text(problem).font(.callout).foregroundStyle(theme.err.color).control("problem:" + id, problem)
            } else if let note { Text(note).font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true) }
        }
    }
}
