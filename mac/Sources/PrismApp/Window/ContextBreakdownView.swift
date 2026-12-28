import Charts
import PrismRuntime
import PrismUI
import SwiftUI

/// What fills a conversation's context, as `/context` shows it.
struct ContextBreakdownView: View {
    private struct Slice: Identifiable {
        let id: Int
        let label: String
        let tokens: Int
        let color: Color
    }

    let breakdown: ContextBreakdown
    let close: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Context usage").font(.headline).foregroundStyle(theme.strong.color)
                Text("\(breakdown.modelId) · \(total)\(breakdown.measured ? "" : ", estimated")").foregroundStyle(theme.secondary.color).textSelection(.enabled)
            }
            HStack(alignment: .top, spacing: 24) {
                Chart(slices) { slice in
                    SectorMark(angle: .value("Tokens", slice.tokens), innerRadius: .ratio(0.62), angularInset: 1).foregroundStyle(slice.color).cornerRadius(2)
                }
                .chartLegend(.hidden)
                .frame(width: 150, height: 150)
                .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(slices) { slice in
                        HStack(spacing: 8) {
                            RoundedRectangle(cornerRadius: 3).fill(slice.color).frame(width: 10, height: 10)
                            Text(slice.label)
                            Spacer(minLength: 16)
                            Text(share(slice.tokens)).foregroundStyle(theme.secondary.color).monospacedDigit()
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(breakdown.compactionThresholdPercent.map { "Auto-compaction at \($0)% of the window" } ?? "Auto-compaction is off")
                Text("\(count(breakdown.mcpTools, "MCP tool")) (\(breakdown.deferredTools) loaded on demand) · \(count(breakdown.skills, "skill"))")
            }
            .font(.callout)
            .foregroundStyle(theme.secondary.color)
            HStack {
                Spacer()
                PressButton("context-done", "Done", action: close).keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 500)
    }

    private var slices: [Slice] {
        var list = breakdown.categories.enumerated().map { Slice(id: $0, label: $1.label, tokens: $1.tokens, color: theme.chart[$0 % theme.chart.count].color) }
        if let free = breakdown.freeTokens { list.append(Slice(id: -1, label: "Free space", tokens: free, color: theme.selected.color)) }
        return list
    }

    private var total: String {
        let used = breakdown.usedTokens.shortCount
        return breakdown.windowTokens.map { "\(used) of \($0.shortCount) tokens (\(Self.percent(breakdown.usedTokens, of: $0)))" } ?? "\(used) tokens"
    }

    private func share(_ tokens: Int) -> String {
        tokens.shortCount + (breakdown.windowTokens.map { " (\(Self.percent(tokens, of: $0)))" } ?? "")
    }

    static func percent(_ tokens: Int, of window: Int) -> String {
        let percent = Double(tokens) / Double(max(window, 1)) * 100
        if percent > 0, percent < 0.05 { return "<0.1%" }
        return percent > 0 && percent < 1 ? String(format: "%.1f%%", percent) : "\(Int(percent.rounded()))%"
    }

    private func count(_ number: Int, _ noun: String) -> String { "\(number) \(noun)\(number == 1 ? "" : "s")" }
}

extension Int {
    /// A count for a narrow place: 950, 12.3k, 1.2M.
    var shortCount: String { formatted(.number.notation(.compactName).precision(.significantDigits(1...3))) }
}
