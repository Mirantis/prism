import PrismRuntime
import PrismUI
import SwiftUI

/// Where the money of a time went: a row for each source, model or purpose. Tasks, webhooks and goals open to a list.
struct SpendingBreakdown: View {
    let client: RuntimeClient
    let model: SpendingModel
    let time: String
    @State private var grouping = "category"
    @State private var open: Set<String> = []
    @State private var explains = false
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Where it went, \(time)").font(.headline).foregroundStyle(theme.strong.color)
                Spacer()
                NamedPicker(id: "spending-grouping", title: "", selection: $grouping, choices: [("category", "Source"), ("model", "Model"), ("purpose", "Purpose")]).pickerStyle(.segmented).fixedSize()
            }
            PageCard {
                if let summary = model.summary {
                    let entries = grouping == "model" ? summary.byModel : grouping == "category" ? summary.byCategory : summary.byPurpose
                    ForEach(entries) { row($0, summary.costUsd) }
                    if entries.isEmpty { EmptyRow(text: "Nothing spent \(time).") }
                    if summary.unpricedCalls > 0 { unpriced(summary.unpricedCalls) }
                }
            }
        }
    }

    @ViewBuilder private func row(_ entry: SpendEntry, _ whole: Double) -> some View {
        if grouping == "category", SpendingWords.listed.contains(entry.id) {
            let isOpen = open.contains(entry.id)
            PageRow {
                VStack(alignment: .leading, spacing: 10) {
                    PressButton("spending-source:" + entry.id, name(entry), value: isOpen ? "open" : "closed") { open.formSymmetricDifference([entry.id]) } content: { line(entry, whole, chevron: isOpen).contentShape(.rect) }
                        .buttonStyle(.plain)
                    if isOpen, let range = model.range { SpendingSources(client: client, category: entry.id, from: range.from, to: range.to).id(range.from) }
                }
            }
        } else { PageRow { line(entry, whole) } }
    }

    private func line(_ entry: SpendEntry, _ whole: Double, chevron: Bool? = nil) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(name(entry)).foregroundStyle(theme.strong.color).lineLimit(1).truncationMode(.middle).help(entry.id)
                if let chevron { Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(theme.secondary.color).rotationEffect(.degrees(chevron ? 90 : 0)) }
                Spacer()
                Text(whole > 0 ? "\(Int((entry.costUsd / whole * 100).rounded())) %" : "0 %").monospacedDigit().foregroundStyle(theme.secondary.color)
                Text(SpendingWords.money(entry.costUsd)).monospacedDigit().foregroundStyle(theme.strong.color).frame(minWidth: 64, alignment: .trailing)
            }
            Share(part: entry.costUsd, whole: whole)
        }
    }

    private func name(_ entry: SpendEntry) -> String {
        grouping == "model" ? SpendingWords.model(entry.id) : grouping == "category" ? SpendingWords.category(entry.id) : SpendingWords.purpose(entry.id)
    }

    private func unpriced(_ count: Int) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            PressButton("spending-unpriced", "\(SpendingWords.calls(count)) without a price") { explains.toggle() } content: {
                Label("\(SpendingWords.calls(count)) without a price, so the real sum is higher.", systemImage: "info.circle").contentShape(.rect)
            }
            .buttonStyle(.plain)
            if explains {
                Text("A call has no price when its model is a name that only your setup knows, when it is a transcription billed by the minute, or when the model is newer than the price list. Earlier calls get their price as soon as the list has it.")
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .font(.callout).foregroundStyle(theme.secondary.color).padding(16)
    }
}
