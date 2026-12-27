import PrismRuntime
import PrismUI
import SwiftUI

extension EventCheck {
    /// The command, or the server and its tool.
    var summary: String { command ?? [server, tool].compactMap { $0 }.joined(separator: " / ") }

    /// Every part of the check with its name.
    var parts: [(name: String, text: String)] {
        guard kind != "command" else { return [("Command", command ?? "")] }
        let text = arguments.flatMap { try? JSONEncoder().encode($0) }.map { String(decoding: $0, as: UTF8.self) }
        return [("MCP server", server), ("Tool", tool), ("Arguments", text == "{}" ? nil : text), ("jq", jq)].compactMap { name, text in text.map { (name, $0) } }
    }
}

/// Where a task that waits for something new looks for it.
struct EventCheckView: View {
    let check: EventCheck
    @Environment(\.theme) private var theme

    var body: some View {
        Grid(alignment: .topLeading, horizontalSpacing: 14, verticalSpacing: 6) {
            ForEach(check.parts, id: \.name) { part in
                GridRow {
                    Text(part.name).foregroundStyle(theme.secondary.color)
                    Text(part.text).font(.callout.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .control("event-check", "Check", value: check.summary)
    }
}
