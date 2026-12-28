import PrismUI
import SwiftUI

/// The update notice, at the end of the sidebar.
struct UpdateCard: View {
    let center: UpdateCenter
    @Environment(\.theme) private var theme

    var body: some View {
        if let notice = center.notice {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(notice.title).fontWeight(.medium).foregroundStyle(theme.strong.color)
                    Text(notice.detail).font(.callout).foregroundStyle(notice.isError ? theme.err.color : theme.secondary.color).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                if let action = notice.action { PressButton("update", action) { center.update() }.disabled(notice.isBlocked) } else { ProgressView().controlSize(.small) }
            }
            .padding(10)
            .background(theme.card.color, in: .rect(cornerRadius: 10))
            .overlay { RoundedRectangle(cornerRadius: 10).stroke(theme.border.color) }
            .padding(.horizontal, 10)
            .control("update-notice", notice.title, value: notice.detail)
        }
    }
}
