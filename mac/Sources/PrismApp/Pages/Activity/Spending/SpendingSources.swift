import PrismRuntime
import PrismUI
import SwiftUI

/// What each scheduled task, webhook or goal cost in a time.
struct SpendingSources: View {
    let category: String
    @State private var remote: Remote<[SourceSpend]>
    @Environment(\.theme) private var theme

    init(client: RuntimeClient, category: String, from: Date, to: Date) {
        self.category = category
        _remote = State(initialValue: Remote { try await client.spendingSources(category, from: from, to: to) })
    }

    var body: some View {
        RemoteView(remote: remote) { list in
            VStack(spacing: 6) {
                ForEach(list) { source in
                    let name = source.name ?? SpendingWords.unnamed(category, id: source.sourceId)
                    HStack {
                        Text(name).lineLimit(1).foregroundStyle(source.name == nil ? theme.secondary.color : theme.body.color)
                        Spacer()
                        Text(SpendingWords.calls(source.calls)).foregroundStyle(theme.secondary.color)
                        Text(SpendingWords.money(source.costUsd)).monospacedDigit().frame(minWidth: 64, alignment: .trailing)
                    }
                    .control("spending-source-item:" + source.id, name, value: SpendingWords.money(source.costUsd))
                }
            }
            .font(.callout)
            .padding(.leading, 14)
        }
    }
}
