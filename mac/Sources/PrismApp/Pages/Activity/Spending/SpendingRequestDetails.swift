import PrismRuntime
import PrismUI
import SwiftUI

/// What the model calls of one request were for, with their tokens and the part of each prompt that came from the cache.
struct SpendingRequestDetails: View {
    @State private var remote: Remote<RequestSpendDetail>
    @Environment(\.theme) private var theme

    init(client: RuntimeClient, request: String) {
        _remote = State(initialValue: Remote { try await client.spendingRequest(request) })
    }

    var body: some View {
        RemoteView(remote: remote) { value in
            VStack(alignment: .leading, spacing: 10) {
                Grid(alignment: .trailing, horizontalSpacing: 18, verticalSpacing: 6) {
                    GridRow {
                        Text("For").gridColumnAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                        ForEach(["In", "Out", "Cached", "Cost"], id: \.self) { Text($0) }
                    }
                    .foregroundStyle(theme.secondary.color)
                    ForEach(value.byPurpose) { entry in
                        GridRow {
                            Text(SpendingWords.purpose(entry.id) + " · " + SpendingWords.calls(entry.calls)).lineLimit(1)
                            Text(UsageView.short(entry.inputTokens))
                            Text(UsageView.short(entry.outputTokens))
                            Text(entry.inputTokens > 0 ? "\(Int((Double(entry.cacheReadTokens) / Double(entry.inputTokens) * 100).rounded())) %" : "–")
                            Text(SpendingWords.money(entry.costUsd)).foregroundStyle(theme.strong.color)
                        }
                        .monospacedDigit()
                        .control("spending-purpose:" + entry.id, SpendingWords.purpose(entry.id), value: SpendingWords.money(entry.costUsd))
                    }
                }
                Text(value.byModel.map { SpendingWords.model($0.id) }.joined(separator: ", ") + (value.unpricedCalls > 0 ? " · \(SpendingWords.calls(value.unpricedCalls)) without a price" : ""))
                    .foregroundStyle(theme.secondary.color)
            }
            .font(.callout)
        }
    }
}
