import PrismRuntime
import PrismUI
import SwiftUI

/// One request of a conversation: what started it and what it cost. It opens to its model calls.
struct SpendingRequestRow: View {
    let client: RuntimeClient
    let request: ThreadSpendDetail.Request
    @State private var isOpen = false
    @Environment(\.theme) private var theme

    var body: some View {
        let kind = SpendingWords.request(request.kind)
        PageRow {
            VStack(alignment: .leading, spacing: 10) {
                PressButton("spending-request:" + request.requestId, request.preview.map(SpendingWords.names) ?? kind, value: isOpen ? "open" : "closed") { isOpen.toggle() } content: {
                    HStack(spacing: 10) {
                        Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(theme.secondary.color).rotationEffect(.degrees(isOpen ? 90 : 0))
                        VStack(alignment: .leading, spacing: 3) {
                            Text(request.preview.map(SpendingWords.names) ?? kind).foregroundStyle(theme.strong.color).lineLimit(1)
                            Text([request.preview == nil ? nil : kind, request.firstCallAt.formatted(.relative(presentation: .named)), SpendingWords.calls(request.calls)].compactMap { $0 }.joined(separator: " · "))
                                .font(.callout).foregroundStyle(theme.secondary.color)
                        }
                        Spacer()
                        Text(SpendingWords.money(request.costUsd)).monospacedDigit().foregroundStyle(theme.strong.color)
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                if isOpen { SpendingRequestDetails(client: client, request: request.requestId).padding(.leading, 18) }
            }
        }
    }
}
