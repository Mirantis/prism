import Foundation
import PrismRuntime

/// Lays out what the agent did on the way to a reply: its thinking and its tool calls, folded.
extension RowComposer {
    /// A pressable line with a chevron. Returns whether its content is open.
    private mutating func fold(_ id: String, open: Set<String>, icon: String?, dot: InkRole? = nil, _ parts: [(text: String, bold: Bool, mono: Bool, ink: InkRole)]) -> Bool {
        let isOpen = open.contains(id)
        let top = y
        y += 4
        let size = style.labelSize
        decorate(.symbol(isOpen ? "chevron.down" : "chevron.right", .faint), CGRect(x: left, y: y + size * 0.2, width: size * 0.75, height: size * 0.75))
        var indent = size + 4
        if let icon {
            decorate(.symbol(icon, .secondary), CGRect(x: left + indent, y: y + size * 0.05, width: size * 1.05, height: size * 1.05))
            indent += size + 7
        }
        if let dot {
            decorate(.dot(dot), CGRect(x: left + indent, y: y + size * 0.36, width: 7, height: 7))
            indent += 14
        }
        inset(left: indent) { $0.labels(parts, size: size) }
        y += 4
        let right = lines.suffix(parts.count).map { $0.x + $0.width }.max() ?? left
        act("fold:" + id, parts.map(\.text).joined(separator: " "), CGRect(x: left - 4, y: top, width: right - left + 12, height: y - top))
        return isOpen
    }

    mutating func addReasoning(_ texts: [String], id: String, open: Set<String>) {
        let title = texts.count == 1 ? "Thinking" : "Thinking · \(texts.count) steps"
        guard fold("think:" + id, open: open, icon: "brain", [(title, false, false, .secondary)]) else { return }
        y += 4
        let top = y
        inset(left: 14) { column in
            for (index, text) in texts.enumerated() {
                if index > 0 { column.y += 10 }
                let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                column.place(column.style.plain(trimmed, size: column.style.bodySize * 0.93, ink: .secondary))
            }
        }
        decorate(.quoteBar, CGRect(x: left, y: top, width: 2, height: y - top))
        y += 4
    }

    mutating func addToolCalls(_ calls: [ToolCall], id: String, open: Set<String>) {
        let failed = calls.count { !$0.success }
        let title = "\(calls.count) tool\(calls.count == 1 ? "" : "s") used"
        var parts = [(title, false, false, InkRole.secondary)]
        if failed > 0 { parts.append(("\(failed) failed", true, false, .err)) }
        guard fold("tools:" + id, open: open, icon: "wrench.and.screwdriver", parts) else { return }
        y += 4
        box(.card, padding: CGSize(width: 10, height: 6)) { column in
            for (index, call) in calls.enumerated() { column.addToolCall(call, id: "call:\(id):\(index)", open: open) }
        }
    }

    /// One call: its name, its most telling argument and, when open, every argument and the output.
    public mutating func addToolCall(_ call: ToolCall, id: String, open: Set<String>) {
        let details = ToolCallText(call)
        let size = style.labelSize
        let isOpen = fold(id, open: open, icon: nil, dot: call.success ? .ok : .err,
                          [(details.name, true, false, .body), (details.preview, false, true, .secondary)])
        guard isOpen else { return }
        y += 4
        inset(left: size + 4) { column in
            if !details.arguments.isEmpty {
                column.label("INPUT", size: column.style.captionSize * 0.92, bold: true, ink: .faint)
                column.y += 3
                for argument in details.arguments {
                    let line = NSMutableAttributedString(attributedString: column.style.plain(argument.name + ": ", size: size, mono: true, ink: .secondary))
                    line.append(column.style.plain(argument.value, size: size, mono: true))
                    column.place(line)
                    column.y += 2
                }
                column.y += 8
            }
            if !call.success && call.output.isEmpty { column.place(column.style.plain("Tool execution failed", size: size, ink: .err)) }
            if !call.output.isEmpty { column.addOutput(call, details: details, id: id, open: open) }
        }
        y += 8
    }

    private mutating func addOutput(_ call: ToolCall, details: ToolCallText, id: String, open: Set<String>) {
        let size = style.labelSize
        let cut = call.truncated.map { " · CUT, \(ToolCallText.count($0.keptChars)) OF \(ToolCallText.count($0.totalChars)) CHARACTERS" } ?? ""
        label("OUTPUT" + cut, size: style.captionSize * 0.92, bold: true, ink: .faint)
        y += 4
        let isFull = open.contains("full:" + id)
        box(.codeBox, padding: CGSize(width: 10, height: 8)) {
            $0.place($0.style.plain(isFull ? details.output : details.shortOutput, size: size, mono: true))
        }
        guard details.isCut else { return }
        y += 5
        let title = isFull ? "Show less" : "Show full output (\(ToolCallText.count(details.output.count)) characters)"
        let rect = label(title, size: size, ink: .link)
        act("fold:full:" + id, title, rect.insetBy(dx: -4, dy: -4))
    }
}

/// How a tool call reads to a person.
public struct ToolCallText {
    static let priority = ["command", "query", "prompt", "task", "name", "path", "key", "url"]
    let name: String
    let arguments: [(name: String, value: String)]
    let preview: String
    let output: String
    let shortOutput: String
    var isCut: Bool { output != shortOutput }

    init(_ call: ToolCall) {
        name = Self.title(call.tool)
        let fields = (try? JSONDecoder().decode(JSONValue.self, from: Data(call.input.utf8)))?.object
        if let fields {
            let known = Self.priority.filter { fields[$0] != nil }
            let order = known + fields.keys.filter { !known.contains($0) }.sorted()
            arguments = order.map { ($0, Self.text(fields[$0]!)) }
        } else {
            arguments = call.input.isEmpty ? [] : [("input", call.input)]
        }
        let line = (arguments.first?.value ?? "").split(separator: "\n").first.map(String.init) ?? ""
        preview = line.count > 90 ? line.prefix(87) + "…" : line
        var full = call.output
        if let first = full.first(where: { !$0.isWhitespace }), "{[".contains(first), full.utf8.count < 200_000,
            let object = try? JSONSerialization.jsonObject(with: Data(full.utf8)),
            let pretty = try? JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .withoutEscapingSlashes, .sortedKeys]) {
            full = String(decoding: pretty, as: UTF8.self)
        }
        output = full
        let lines = full.split(separator: "\n", maxSplits: 6, omittingEmptySubsequences: false)
        let head = lines.count > 6 ? lines.prefix(6).joined(separator: "\n") : full
        shortOutput = head.count > 400 ? head.prefix(400) + "…" : head
    }

    public static func name(_ tool: String) -> String { title(tool) }
    static func title(_ tool: String) -> String {
        tool.replacing(/([a-z])([A-Z])/) { "\($0.1) \($0.2)" }.split(whereSeparator: { "_ -".contains($0) })
            .map { shortNames.contains($0.lowercased()) ? $0.uppercased() : $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
    }
    private static let shortNames: Set<String> = ["ui", "id", "url", "mcp", "api", "pdf", "aws", "sql"]

    static func text(_ value: JSONValue) -> String {
        value.string ?? String(decoding: (try? Wire.encoder().encode(value)) ?? Data(), as: UTF8.self)
    }

    static func count(_ n: Int) -> String { n >= 1000 ? String(format: "%.1fK", Double(n) / 1000) : String(n) }
}
