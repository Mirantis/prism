import CoreText
import Foundation

/// One laid-out line. `x` and `baseline` are from the row's top left corner.
public struct TextLine: @unchecked Sendable {
    public let line: CTLine
    public internal(set) var x: CGFloat
    public internal(set) var baseline: CGFloat
    public let ascent: CGFloat
    public let descent: CGFloat
    public let width: CGFloat
    /// The line's characters in the row's `text`, in UTF-16 units. Empty for a label, which a selection skips.
    public let range: Range<Int>
    /// What to add to an index in `line` to get an index in the row's `text`.
    let shift: Int

    public var top: CGFloat { baseline - ascent }
    public var bottom: CGFloat { baseline + descent }
    public var isLabel: Bool { range.isEmpty }

    public func offset(at index: Int) -> CGFloat { x + CTLineGetOffsetForStringIndex(line, index - shift, nil) }
}

/// A shape behind or beside the text.
public struct Decoration: Sendable, Hashable {
    public enum Kind: Sendable, Hashable {
        case ownBubble, otherBubble, card, codeBox, quoteBar, rule, tableHeader, tableFrame, chip, note, errorNote
        case dot(InkRole)
        case symbol(String, InkRole)
    }
    public let kind: Kind
    public internal(set) var rect: CGRect
}

/// An area that does something when it is pressed.
public struct RowAction: Sendable, Hashable {
    public let id: String
    public let label: String
    public internal(set) var rect: CGRect
}

/// A place in the row for a view, such as a chart or an image.
public struct Slot: Sendable, Hashable {
    public let id: String
    public let content: SlotContent
    public internal(set) var rect: CGRect
}

/// A table in the row, for a copy that a spreadsheet can read.
public struct RowTable: Sendable {
    public internal(set) var rect: CGRect
    let cells: [[String]]

    /// One line for each row, with a tab between cells.
    public var text: String {
        cells.map { row in row.map { $0.split(whereSeparator: { $0.isNewline || $0 == "\t" }).joined(separator: " ") }.joined(separator: "\t") }.joined(separator: "\n")
    }
}

/// A message at one width: where each line, shape and view goes. It never changes after `init`, and Core
/// Text lines are safe to read from any thread, so it is made off the main thread and drawn on it.
public final class RowLayout: @unchecked Sendable {
    public let width: CGFloat
    public let height: CGFloat
    /// The text a selection covers, with one newline between blocks and a tab between table cells.
    public let text: String
    public let lines: [TextLine]
    public let decorations: [Decoration]
    public let links: [(range: Range<Int>, url: URL)]
    public let actions: [RowAction]
    public let slots: [Slot]
    public let tables: [RowTable]
    /// The code behind each copy button, by its action's id.
    public let codes: [String: String]
    let attributed: NSAttributedString

    public init(width: CGFloat, style: TextStyle = TextStyle(), measured: [String: CGFloat] = [:],
                _ build: (inout RowComposer) -> Void) {
        var composer = RowComposer(width: width, style: style, measured: measured)
        build(&composer)
        self.width = width
        height = ceil(composer.y)
        attributed = NSAttributedString(attributedString: composer.text)
        text = composer.text.string
        lines = composer.lines
        decorations = composer.decorations
        links = composer.links
        actions = composer.actions
        slots = composer.slots
        tables = composer.tables
        codes = composer.codes
    }

    public convenience init(blocks: [MarkdownBlock], width: CGFloat, style: TextStyle = TextStyle()) {
        self.init(width: width, style: style) { $0.add(blocks) }
    }

    public var length: Int { attributed.length }

    /// The character nearest to a point, as a caret position in `text`.
    public func index(at point: CGPoint) -> Int {
        guard let line = nearestLine(to: point) else { return 0 }
        let local = CTLineGetStringIndexForPosition(line.line, CGPoint(x: point.x - line.x, y: 0))
        guard local != kCFNotFound else { return line.range.lowerBound }
        return min(max(local + line.shift, line.range.lowerBound), line.range.upperBound)
    }

    public func isText(at point: CGPoint) -> Bool {
        lines.contains { !$0.isLabel && point.y >= $0.top - 3 && point.y <= $0.bottom + 3 && point.x >= $0.x - 4 && point.x <= $0.x + $0.width + 4 }
    }

    public func link(at point: CGPoint) -> URL? {
        links.first { link in rects(for: link.range).contains { $0.contains(point) } }?.url
    }

    public func action(at point: CGPoint) -> RowAction? { actions.last { $0.rect.contains(point) } }

    /// The areas to highlight for a range, one per line.
    public func rects(for range: Range<Int>) -> [CGRect] {
        lines.compactMap { line in
            let part = range.clamped(to: line.range)
            guard !part.isEmpty else { return nil }
            let a = line.offset(at: part.lowerBound)
            let b = line.offset(at: part.upperBound)
            return CGRect(x: min(a, b), y: line.top, width: abs(b - a), height: line.bottom - line.top)
        }
    }

    /// The word around an index, or the whole block for a triple click.
    public func word(at index: Int) -> Range<Int> {
        guard length > 0 else { return 0..<0 }
        let range = attributed.doubleClick(at: min(index, length - 1))
        return range.location..<range.location + range.length
    }

    public func block(at index: Int) -> Range<Int> {
        let range = (text as NSString).paragraphRange(for: NSRange(location: min(index, length), length: 0))
        let end = range.location + range.length
        let hasBreak = end > range.location && (text as NSString).character(at: end - 1) == 10
        return range.location..<(hasBreak ? end - 1 : end)
    }

    /// Table cells share a height, so the horizontal distance decides between them.
    private func nearestLine(to point: CGPoint) -> TextLine? {
        func distance(_ line: TextLine) -> (CGFloat, CGFloat) {
            let dy = max(line.top - point.y, 0, point.y - line.bottom)
            return (dy, max(line.x - point.x, 0, point.x - line.x - line.width))
        }
        return lines.lazy.filter { !$0.isLabel }.min { distance($0) < distance($1) }
    }
}

extension NSAttributedString {
    /// The word at an index, by the text system's own word boundaries.
    fileprivate func doubleClick(at index: Int) -> NSRange {
        let text = string as NSString
        var result = NSRange(location: index, length: 1)
        let tokenizer = CFStringTokenizerCreate(nil, text, CFRange(location: 0, length: text.length), kCFStringTokenizerUnitWord, nil)
        if !CFStringTokenizerGoToTokenAtIndex(tokenizer, index).isEmpty {
            let token = CFStringTokenizerGetCurrentTokenRange(tokenizer)
            result = NSRange(location: token.location, length: token.length)
        }
        return result
    }
}
