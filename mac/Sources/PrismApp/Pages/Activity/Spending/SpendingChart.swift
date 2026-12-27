import PrismRuntime
import PrismUI
import SwiftUI

/// The money of each period as a bar with a part for each kind. A bar is a button that chooses its period.
struct SpendingChart: View {
    let periods: [SpendPeriods.Period]
    let length: SpendingPeriod
    let selected: String?
    let choose: (String) -> Void
    @State private var hovered: String?
    @Environment(\.theme) private var theme

    private static let height = 180.0
    private static let lines = 4

    var body: some View {
        let top = SpendingWords.top(periods.map(\.costUsd).max() ?? 0)
        VStack(alignment: .leading, spacing: 14) {
            heading.frame(height: 16)
            HStack(alignment: .top, spacing: 10) {
                axis(top)
                VStack(spacing: 6) {
                    HStack(spacing: 2) { ForEach(periods) { bar($0, top) } }.frame(height: Self.height).background { grid }
                    labels
                }
            }
        }
    }

    /// The colours' names, and what the bar under the pointer says.
    private var heading: some View {
        HStack(spacing: 14) {
            ForEach(SpendingWords.kinds, id: \.self) { kind in
                HStack(spacing: 5) {
                    RoundedRectangle(cornerRadius: 2).fill(color(kind)).frame(width: 9, height: 9)
                    Text(SpendingWords.kind(kind))
                }
            }
            Spacer()
            if let period = periods.first(where: { $0.start == hovered ?? selected }) { Text(reading(period)).monospacedDigit().foregroundStyle(theme.strong.color).lineLimit(1) }
        }
        .font(.callout)
        .foregroundStyle(theme.secondary.color)
    }

    private func reading(_ period: SpendPeriods.Period) -> String {
        let parts = SpendingWords.kinds.filter { period.costUsdByKind[$0] ?? 0 > 0 }
        let kinds = parts.count > 1 ? parts.map { SpendingWords.kind($0) + " " + SpendingWords.money(period.costUsdByKind[$0] ?? 0) } : []
        let unpriced = period.unpricedCalls > 0 ? [SpendingWords.calls(period.unpricedCalls) + " without a price"] : []
        return ([length.label(period.start, isLong: true) + "  " + SpendingWords.money(period.costUsd)] + kinds + unpriced).joined(separator: " · ")
    }

    private func axis(_ top: Double) -> some View {
        VStack(alignment: .trailing, spacing: 0) {
            ForEach(0...Self.lines, id: \.self) { line in
                Text((top * Double(Self.lines - line) / Double(Self.lines)).formatted(.currency(code: "USD").presentation(.narrow).precision(.fractionLength(2...4)))).frame(height: 12)
                if line < Self.lines { Spacer(minLength: 0) }
            }
        }
        .font(.system(size: 11)).monospacedDigit().foregroundStyle(theme.secondary.color)
        .frame(height: Self.height + 12).offset(y: -6)
        .accessibilityHidden(true)
    }

    private var grid: some View {
        VStack(spacing: 0) {
            ForEach(0...Self.lines, id: \.self) { line in
                Rectangle().fill(line == Self.lines ? theme.faint.color : theme.border.color).frame(height: 1)
                if line < Self.lines { Spacer(minLength: 0) }
            }
        }
    }

    private func bar(_ period: SpendPeriods.Period, _ top: Double) -> some View {
        PressButton("spending-bar:" + period.start, length.label(period.start, isLong: true), value: SpendingWords.money(period.costUsd)) { choose(period.start) } content: {
            VStack(spacing: 1) {
                Spacer(minLength: 0)
                ForEach(SpendingWords.kinds.reversed().filter { period.costUsdByKind[$0] ?? 0 > 0 }, id: \.self) { kind in
                    Rectangle().fill(color(kind)).frame(height: max(1, Self.height * (period.costUsdByKind[kind] ?? 0) / top))
                }
            }
            .frame(maxWidth: 32)
            .clipShape(.rect(topLeadingRadius: 3, topTrailingRadius: 3))
            .opacity(selected == nil || selected == period.start ? 1 : 0.35)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(hovered == period.start ? theme.selected.color.opacity(0.6) : .clear)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityValue(SpendingWords.money(period.costUsd))
        .accessibilityAddTraits(selected == period.start ? .isSelected : [])
        .onHover { hovered = $0 ? period.start : hovered == period.start ? nil : hovered }
    }

    private var labels: some View {
        HStack(spacing: 2) {
            ForEach(Array(periods.enumerated()), id: \.element.id) { index, period in
                Text((periods.count - 1 - index).isMultiple(of: length.labelStep) ? length.label(period.start) : "").fixedSize().frame(maxWidth: .infinity)
            }
        }
        .font(.system(size: 11)).foregroundStyle(theme.secondary.color)
        .accessibilityHidden(true)
    }

    private func color(_ kind: String) -> Color { theme.chart[(SpendingWords.kinds.firstIndex(of: kind) ?? 0) % theme.chart.count].color }
}
