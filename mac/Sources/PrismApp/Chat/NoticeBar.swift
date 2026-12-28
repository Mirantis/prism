import PrismUI
import SwiftUI

/// One line about the state of the conversation, with what the person can do about it.
struct NoticeBar: View {
    struct Notice {
        let id: String
        let text: String
        var isError = false
        var symbol: String?
        var link: (title: String, url: URL)?
        var action: (title: String, run: () -> Void)?
    }

    let notice: Notice
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: notice.symbol ?? (notice.isError ? "exclamationmark.triangle.fill" : "hourglass")).foregroundStyle(notice.isError ? theme.warn.color : theme.secondary.color)
            Text(notice.text).lineLimit(2).textSelection(.enabled)
            if let link = notice.link { Link(link.title, destination: link.url).foregroundStyle(theme.accent.color) }
            if let action = notice.action { PressButton("notice-action", action.title, action: action.run).buttonStyle(.borderless).foregroundStyle(theme.accent.color) }
        }
        .font(.callout)
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(theme.card.color, in: .rect(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).stroke(theme.border.color) }
        .control("notice:" + notice.id, notice.text)
    }
}
