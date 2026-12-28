import PrismText
import PrismUI
import SwiftUI

/// Code in the colours that the conversation gives it.
struct CodeText: View {
    let code: String
    let language: String
    @Environment(\.theme) private var theme

    var body: some View {
        Text(coloured).font(.callout.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            .padding(12).frame(maxWidth: .infinity, alignment: .leading).background(theme.band.color, in: .rect(cornerRadius: 10))
    }

    private var coloured: AttributedString {
        var text = AttributedString(code)
        text.foregroundColor = theme.body.color
        for token in SyntaxHighlighter.tokens(in: code, language: language) {
            if let range = Range(token.range, in: text) { text[range].foregroundColor = theme.ink(token.role).color }
        }
        return text
    }
}
