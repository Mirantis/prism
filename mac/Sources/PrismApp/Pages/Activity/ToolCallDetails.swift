import PrismRuntime
import PrismUI
import SwiftUI

/// What a tool received and what it answered. Long text shows whole when the person asks for it.
struct ToolCallDetails: View {
    private static let short = 4000

    let id: String
    let call: ToolCall
    @State private var isWhole = false
    @Environment(\.theme) private var theme

    var body: some View {
        block("Input", call.input)
        block("Output", call.output)
        if let cut = call.truncated { Text("Prism kept \(cut.keptChars.formatted()) of \(cut.totalChars.formatted()) characters of the output.").font(.caption).foregroundStyle(theme.secondary.color) }
        if max(call.input.count, call.output.count) > Self.short {
            PressButton("whole-call:" + id, isWhole ? "Show Less" : "Show All of It") { isWhole.toggle() }.buttonStyle(.link)
        }
    }

    @ViewBuilder private func block(_ title: String, _ text: String) -> some View {
        if !text.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.caption).foregroundStyle(theme.secondary.color)
                Text(isWhole || text.count <= Self.short ? text : text.prefix(Self.short) + "…").font(.callout.monospaced()).textSelection(.enabled)
                    .padding(10).frame(maxWidth: .infinity, alignment: .leading).background(theme.band.color, in: .rect(cornerRadius: 8))
            }
        }
    }
}
