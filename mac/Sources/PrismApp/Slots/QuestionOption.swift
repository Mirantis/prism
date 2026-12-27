import PrismRuntime
import PrismUI
import SwiftUI

/// One answer of a question, with the number key that chooses it.
struct QuestionOption: View {
    let number: Int
    let option: QuestionCard.Option
    let isRecommended: Bool
    let isMultiple: Bool
    let isChosen: Bool
    let choose: () -> Void
    @State private var isHovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        PressButton("option:" + option.label, option.label, action: choose) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: symbol).foregroundStyle(isChosen ? theme.accent.color : theme.faint.color)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        Text(option.label).fontWeight(.medium).foregroundStyle(theme.strong.color)
                        if isRecommended {
                            Text("Recommended").font(.caption).foregroundStyle(theme.accent.color).padding(.horizontal, 6).padding(.vertical, 1)
                                .background(theme.accent.color.opacity(0.14), in: .capsule)
                        }
                    }
                    if let detail = option.detail { Text(detail).font(.callout).foregroundStyle(theme.secondary.color) }
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Text("\(number)").font(.callout).monospacedDigit().foregroundStyle(theme.faint.color)
            }
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 8)
            .padding(.vertical, 7)
            .background(isChosen || isHovered ? theme.selected.color : .clear, in: .rect(cornerRadius: 8))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .accessibilityAddTraits(isChosen ? .isSelected : [])
        .control("chosen:" + option.label, option.label, value: isChosen ? "on" : "off")
    }

    private var symbol: String {
        isMultiple ? (isChosen ? "checkmark.square.fill" : "square") : (isChosen ? "largecircle.fill.circle" : "circle")
    }
}
