import Foundation

public enum MarkdownParser {
    /// Text that Foundation cannot parse becomes one plain paragraph. With `keepsLines`, a line the person
    /// ended with Return stays a line.
    public static func blocks(_ markdown: String, keepsLines: Bool = false) -> [MarkdownBlock] {
        let options = AttributedString.MarkdownParsingOptions(
            allowsExtendedAttributes: false, interpretedSyntax: .full, failurePolicy: .returnPartiallyParsedIfPossible)
        guard let parsed = try? AttributedString(markdown: markdown, options: options) else {
            return [MarkdownBlock(kind: .paragraph, text: AttributedString(markdown))]
        }
        var builder = Builder(keepsLines: keepsLines)
        for (intent, range) in parsed.runs[\.presentationIntent] {
            builder.add(AttributedString(parsed[range]), intent: intent?.components ?? [])
        }
        return builder.finish()
    }

    private struct Builder {
        let keepsLines: Bool

        init(keepsLines: Bool) { self.keepsLines = keepsLines }

        private var blocks: [MarkdownBlock] = []
        private var markedItems: Set<Int> = []
        private var table: (id: Int, rows: [[AttributedString]])?

        /// `intent` lists the innermost component first.
        mutating func add(_ source: AttributedString, intent: [PresentationIntent.IntentType]) {
            var text = source
            text.presentationIntent = nil
            if let id = intent.first(where: { if case .table = $0.kind { true } else { false } })?.identity {
                addCell(text, tableID: id, intent: intent)
                return
            }
            closeTable()
            let quoted = intent.contains { $0.kind == .blockQuote }
            var kind = kind(of: intent)
            if case .code = kind {
                blocks.append(MarkdownBlock(kind: kind, text: trimmed(text, intent), isQuoted: quoted))
                return
            }
            if keepsLines { text = withLines(text) }
            if case .listItem(let marker?, let depth) = kind, let done = checkbox(in: &text) {
                kind = .listItem(marker: done ? "☑︎" : "☐", depth: marker.isEmpty ? 0 : depth)
            }
            for (image, range) in text.runs[\.imageURL] {
                let part = AttributedString(text[range])
                if let image {
                    blocks.append(MarkdownBlock(kind: .image(url: image, alt: String(part.characters)), isQuoted: quoted))
                } else if kind == .rule || !part.characters.allSatisfy(\.isWhitespace) {
                    blocks.append(MarkdownBlock(kind: kind, text: linked(part), isQuoted: quoted))
                }
            }
            if kind == .rule, text.characters.isEmpty { blocks.append(MarkdownBlock(kind: .rule, isQuoted: quoted)) }
        }

        private func withLines(_ text: AttributedString) -> AttributedString {
            var result = text
            for run in text.runs.reversed() where run.inlinePresentationIntent?.contains(.softBreak) == true {
                result.replaceSubrange(run.range, with: AttributedString("\n"))
            }
            return result
        }

        /// Takes the box of a task list item off its text.
        private func checkbox(in text: inout AttributedString) -> Bool? {
            let start = String(text.characters.prefix(4))
            guard start == "[ ] " || start.lowercased() == "[x] " else { return nil }
            text.removeSubrange(text.startIndex..<text.index(text.startIndex, offsetByCharacters: 4))
            return start != "[ ] "
        }

        /// Makes the web addresses that are written as plain text into links.
        private func linked(_ text: AttributedString) -> AttributedString {
            let plain = String(text.characters)
            guard plain.contains("://") else { return text }
            var result = text
            for match in plain.matches(of: /https?:\/\/[^\s<>"]+[^\s<>".,;:!?)\]'*]/) {
                let start = plain.distance(from: plain.startIndex, to: match.range.lowerBound)
                let length = plain.distance(from: match.range.lowerBound, to: match.range.upperBound)
                let lower = result.index(result.startIndex, offsetByCharacters: start)
                let range = lower..<result.index(lower, offsetByCharacters: length)
                let isPlain = result[range].runs.allSatisfy {
                    $0.link == nil && $0.inlinePresentationIntent?.contains(.code) != true
                }
                if isPlain { result[range].link = URL(string: String(match.output)) }
            }
            return result
        }

        mutating func finish() -> [MarkdownBlock] {
            closeTable()
            return blocks
        }

        private mutating func kind(of intent: [PresentationIntent.IntentType]) -> MarkdownBlock.Kind {
            switch intent.first?.kind {
            case .codeBlock(let language): return .code(language: language)
            case .header(let level): return .heading(level: level)
            case .thematicBreak: return .rule
            default: break
            }
            guard let index = intent.firstIndex(where: { if case .listItem = $0.kind { true } else { false } }),
                case .listItem(let ordinal) = intent[index].kind
            else { return .paragraph }
            let lists = intent.filter { $0.kind == .orderedList || $0.kind == .unorderedList }
            let isFirst = markedItems.insert(intent[index].identity).inserted
            let marker = lists.first?.kind == .orderedList ? "\(ordinal)." : "•"
            return .listItem(marker: isFirst ? marker : nil, depth: max(0, lists.count - 1))
        }

        /// A code block's text ends with the newline before its closing fence.
        private func trimmed(_ text: AttributedString, _ intent: [PresentationIntent.IntentType]) -> AttributedString {
            guard case .codeBlock = intent.first?.kind, text.characters.last == "\n" else { return text }
            return AttributedString(text[..<text.characters.index(before: text.endIndex)])
        }

        private mutating func addCell(_ text: AttributedString, tableID: Int, intent: [PresentationIntent.IntentType]) {
            if table?.id != tableID {
                closeTable()
                table = (tableID, [])
            }
            var row = 0
            var column = 0
            for component in intent {
                if case .tableRow(let index) = component.kind { row = index }
                if case .tableCell(let index) = component.kind { column = index }
            }
            while table!.rows.count <= row { table!.rows.append([]) }
            while table!.rows[row].count <= column { table!.rows[row].append(AttributedString()) }
            table!.rows[row][column] = text
        }

        private mutating func closeTable() {
            guard let open = table else { return }
            blocks.append(MarkdownBlock(kind: .table(rows: open.rows)))
            table = nil
        }
    }
}
