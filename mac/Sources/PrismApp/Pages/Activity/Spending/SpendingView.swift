import PrismRuntime
import PrismUI
import SwiftUI

/// What the model calls cost: over time, by source, and for each conversation.
struct SpendingView: View {
    let app: AppModel
    let window: WindowModel
    @State private var model: SpendingModel
    @Environment(\.theme) private var theme

    init(app: AppModel, window: WindowModel) {
        (self.app, self.window) = (app, window)
        _model = State(initialValue: SpendingModel(client: app.chat.client))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            if let error = model.error { Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color).control("remote-error", error) }
            if let days = model.days { show(days) } else if model.error == nil { ProgressView().controlSize(.small).frame(maxWidth: .infinity) }
        }
        .task(id: model.choice) { await model.follow() }
    }

    @ViewBuilder private func show(_ days: SpendPeriods) -> some View {
        let totals = MonthTotals(days.periods.map { ($0.start, $0.costUsd) })
        StatTiles {
            StatTile(title: "Today", value: SpendingWords.money(totals.today), note: days.periods.last.map { SpendingPeriod.day.label($0.start, isLong: true) } ?? "")
            StatTile(title: "This month", value: SpendingWords.money(totals.thisMonth), note: totals.comparison)
            StatTile(title: "Last month", value: SpendingWords.money(totals.lastMonth), note: totals.lastMonthStart.map { SpendingPeriod.month.label($0, isLong: true) } ?? "")
        }
        Text("An estimate from each model’s list price. Your bill can differ.").font(.callout).foregroundStyle(theme.secondary.color)
        if model.isEmpty {
            PageCard { EmptyRow(text: "Nothing spent yet. Spending appears here after the agent’s first reply.") }
        } else {
            overTime(days.timezone)
            SpendingBreakdown(client: app.chat.client, model: model, time: time)
            conversations
        }
    }

    private func overTime(_ zone: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Over time").font(.headline).foregroundStyle(theme.strong.color)
                    Text("In \(zone) time. Click a bar to see where that money went.").font(.callout).foregroundStyle(theme.secondary.color)
                }
                Spacer()
                NamedPicker(id: "spending-period", title: "", selection: Binding { model.choice.length } set: { model.choose($0) }, choices: SpendingPeriod.allCases.map { ($0, $0.title) })
                    .pickerStyle(.segmented).fixedSize()
            }
            PageCard {
                if let periods = model.periods {
                    SpendingChart(periods: periods, length: model.choice.length, selected: model.choice.period) { model.choose(period: $0) }.padding(16)
                } else { ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 230) }
            }
        }
    }

    private var conversations: some View {
        PageCard(title: "Conversations, \(time)") {
            ForEach(model.threads) { thread in
                PressButton("spending-thread:" + thread.threadId, thread.title.map(SpendingWords.names) ?? "Untitled conversation", value: SpendingWords.money(thread.costUsd)) { window.panel = .spending(thread.threadId) } content: {
                    PageRow {
                        VStack(alignment: .leading, spacing: 6) {
                            HStack(spacing: 14) {
                                Text(thread.title.map(SpendingWords.names) ?? "Untitled conversation").foregroundStyle(theme.strong.color).lineLimit(1)
                                Spacer()
                                Text(thread.lastCallAt.formatted(.relative(presentation: .named))).foregroundStyle(theme.secondary.color)
                                Text(thread.requests == 1 ? "1 request" : "\(thread.requests.formatted()) requests").foregroundStyle(theme.secondary.color)
                                Text(SpendingWords.money(thread.costUsd)).monospacedDigit().foregroundStyle(theme.strong.color).frame(minWidth: 64, alignment: .trailing)
                            }
                            Share(part: thread.costUsd, whole: model.summary?.costUsd ?? 0)
                        }
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
            if model.threads.isEmpty { EmptyRow(text: "No conversation spent anything \(time).") }
            if model.hasMore { PressButton("load-more", "Show More") { Task { await model.loadMore() } }.buttonStyle(.borderless).padding(14).frame(maxWidth: .infinity) }
        }
    }

    /// The time that the lists below the chart are about.
    private var time: String {
        let length = model.choice.length
        guard let selected = model.selected else { return "last \(length.count) \(length.rawValue)s" }
        let label = length.label(selected.start, isLong: true)
        return length == .week ? "w" + label.dropFirst() : label
    }
}
