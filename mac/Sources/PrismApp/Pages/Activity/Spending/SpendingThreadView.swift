import PrismRuntime
import PrismUI
import SwiftUI

/// What one conversation cost: a row for each request, newest first, then the calls that belong to none.
struct SpendingThreadView: View {
    let app: AppModel
    let close: () -> Void
    @State private var remote: Remote<ThreadSpendDetail>
    @Environment(\.theme) private var theme

    init(app: AppModel, thread: String, close: @escaping () -> Void) {
        (self.app, self.close) = (app, close)
        let client = app.chat.client
        _remote = State(initialValue: Remote { try await client.spendingThread(thread) })
    }

    var body: some View {
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                Text(remote.value.map { $0.title.map(SpendingWords.names) ?? "Untitled conversation" } ?? "Conversation").font(.title3.weight(.semibold)).foregroundStyle(theme.strong.color).lineLimit(2)
                if let value = remote.value {
                    Text("\(SpendingWords.money(value.costUsd)) across \(value.requests.count == 1 ? "1 request" : "\(value.requests.count) requests")").foregroundStyle(theme.secondary.color)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(22)
            ScrollView {
                RemoteView(remote: remote) { value in
                    LazyVStack(spacing: 0) {
                        ForEach(value.requests) { SpendingRequestRow(client: app.chat.client, request: $0) }
                        if let rest = value.unattributed { unattributed(rest) }
                    }
                }
            }
            HStack {
                if let value = remote.value, value.opensInChat {
                    PressButton("spending-open-thread", "Open Conversation") {
                        close()
                        app.show(thread: value.threadId)
                    }
                }
                Spacer()
                PressButton("spending-close", "Done", action: close).keyboardShortcut(.defaultAction)
            }
            .padding(18)
        }
        .frame(width: 600, height: 560)
    }

    private func unattributed(_ rest: SpendEntry) -> some View {
        PageRow {
            VStack(alignment: .leading, spacing: 3) {
                Text("Not linked to a request").foregroundStyle(theme.body.color)
                Text(SpendingWords.calls(rest.calls) + (rest.unpricedCalls > 0 ? " · \(rest.unpricedCalls) without a price" : "")).font(.callout).foregroundStyle(theme.secondary.color)
            }
            Spacer()
            Text(SpendingWords.money(rest.costUsd)).monospacedDigit().foregroundStyle(theme.strong.color)
        }
    }
}
