import PrismUI
import SwiftUI

/// Two texts compared line by line.
struct DiffView: View {
    struct Line: Identifiable, Equatable {
        enum Kind { case same, added, removed }
        let id: Int
        let kind: Kind
        let text: String
    }

    let lines: [Line]
    @Environment(\.theme) private var theme

    init(old: String, new: String) { lines = Self.compare(old, new) }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(lines) { line in
                HStack(alignment: .top, spacing: 8) {
                    Text(line.kind == .added ? "+" : line.kind == .removed ? "−" : " ")
                    Text(line.text.isEmpty ? " " : line.text).textSelection(.enabled)
                }
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(color(line.kind))
                .padding(.horizontal, 10)
                .padding(.vertical, 1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(line.kind == .same ? .clear : color(line.kind).opacity(0.1), in: Rectangle())
                .accessibilityLabel((line.kind == .added ? "Added: " : line.kind == .removed ? "Removed: " : "") + line.text)
            }
        }
        .padding(.vertical, 8)
    }

    private func color(_ kind: Line.Kind) -> Color { kind == .added ? theme.ok.color : kind == .removed ? theme.err.color : theme.body.color }

    static func compare(_ old: String, _ new: String) -> [Line] {
        let before = old.components(separatedBy: "\n")
        let after = new.components(separatedBy: "\n")
        var removed = Set<Int>(), added = Set<Int>()
        for change in after.difference(from: before) {
            switch change {
            case .remove(let offset, _, _): removed.insert(offset)
            case .insert(let offset, _, _): added.insert(offset)
            }
        }
        var lines: [Line] = []
        var (i, j) = (0, 0)
        while i < before.count || j < after.count {
            if i < before.count, removed.contains(i) {
                lines.append(Line(id: lines.count, kind: .removed, text: before[i]))
                i += 1
            } else if j < after.count, added.contains(j) {
                lines.append(Line(id: lines.count, kind: .added, text: after[j]))
                j += 1
            } else {
                lines.append(Line(id: lines.count, kind: .same, text: after[j]))
                (i, j) = (i + 1, j + 1)
            }
        }
        return lines
    }
}
