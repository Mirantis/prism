import PrismText
import PrismUI
import SwiftUI

/// The agent at work: moving dots, and the tool it uses now.
struct WorkingView: View {
    let window: WindowModel
    let isQueued: Bool
    @State private var isMoving = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 8) {
            if isQueued {
                Image(systemName: "clock").foregroundStyle(theme.secondary.color)
                Text("Waiting for another conversation to finish")
            } else {
                HStack(spacing: 4) {
                    ForEach(0..<3, id: \.self) { index in
                        Circle().fill(theme.accent.color).frame(width: 6, height: 6)
                            .opacity(isMoving ? 1 : 0.3)
                            .animation(reduceMotion ? nil : .easeInOut(duration: 0.6).repeatForever().delay(Double(index) * 0.15), value: isMoving)
                    }
                }
                if let step = window.conversation?.step { Text(ToolCallText.name(step.tool)).lineLimit(1) }
            }
        }
        .font(.callout)
        .foregroundStyle(theme.secondary.color)
        .frame(height: 22)
        .onAppear { isMoving = true }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(isQueued ? "Waiting for another conversation to finish" : "The agent is working")
        .control("working", isQueued ? "Queued" : "Working", value: window.conversation?.step?.tool)
    }
}
