import PrismRuntime
import PrismUI
import SwiftUI

/// The tokens of a time, in all and for each model.
struct UsageView: View {
    let client: RuntimeClient
    @State private var hours = 24
    @State private var remote: Remote<Usage>?
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            NamedPicker(id: "usage-time", title: "Time", selection: $hours, choices: [(24, "Last 24 hours"), (168, "Last 7 days"), (720, "Last 30 days")]).fixedSize()
            if let remote { RemoteView(remote: remote) { show($0) } }
        }
        .task(id: hours) { remote = Remote { [hours] in try await client.usage(hours: hours) } }
    }

    @ViewBuilder private func show(_ usage: Usage) -> some View {
        StatTiles {
            StatTile(title: "Tokens", value: Self.short(usage.totalTokens), note: usage.totalTokens.formatted())
            StatTile(title: "Input", value: Self.short(usage.inputTokens), note: usage.inputTokens.formatted() + (usage.cacheHitPercent.map { ", \(Int($0.rounded())) % from the cache" } ?? ". This provider does not report a cache."))
            StatTile(title: "Output", value: Self.short(usage.outputTokens), note: usage.outputTokens.formatted())
            StatTile(title: "Model calls", value: usage.calls.formatted())
        }
        PageCard(title: "Models") {
            ForEach(usage.byModel) { model in
                PageRow {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(model.model).foregroundStyle(theme.strong.color).lineLimit(1).truncationMode(.middle)
                            Spacer()
                            Text("\(Self.short(model.totalTokens)) tokens · \(model.calls.formatted()) calls").monospacedDigit().foregroundStyle(theme.secondary.color)
                                .help("\(model.inputTokens.formatted()) in, \(model.outputTokens.formatted()) out")
                        }
                        Share(part: Double(model.totalTokens), whole: Double(usage.totalTokens))
                    }
                }
            }
            if usage.byModel.isEmpty { EmptyRow(text: "No model calls in this time.") }
        }
    }

    static func short(_ number: Int) -> String { number.formatted(.number.notation(.compactName).precision(.fractionLength(0...1))) }
}

/// A thin bar for a part of a whole.
struct Share: View {
    let part: Double
    let whole: Double
    @Environment(\.theme) private var theme

    var body: some View {
        GeometryReader { place in
            Capsule().fill(theme.selected.color)
            Capsule().fill(theme.accent.color).frame(width: whole > 0 ? max(3, place.size.width * part / whole) : 0)
        }
        .frame(height: 5)
        .accessibilityHidden(true)
    }
}
