import CoreText
import Foundation
import PrismRuntime

/// Places text, shapes and views from top to bottom. `RowLayout` keeps the result.
public struct RowComposer {
    public let style: TextStyle
    /// The column that content goes in now.
    private(set) var left: CGFloat = 0
    private(set) var width: CGFloat
    public internal(set) var y: CGFloat = 0
    /// Heights of views that were measured after they were made.
    let measured: [String: CGFloat]
    let text = NSMutableAttributedString()
    private(set) var lines: [TextLine] = []
    private(set) var decorations: [Decoration] = []
    private(set) var links: [(range: Range<Int>, url: URL)] = []
    private(set) var actions: [RowAction] = []
    private(set) var slots: [Slot] = []
    private(set) var tables: [RowTable] = []
    /// The files that the text's images name.
    var attachments: [Attachment] = []

    init(width: CGFloat, style: TextStyle, measured: [String: CGFloat]) {
        self.width = width
        self.style = style
        self.measured = measured
    }

    public mutating func space(_ height: CGFloat) { y += height }

    /// Places content in a narrower column.
    public mutating func inset(left inset: CGFloat, right: CGFloat = 0, _ content: (inout RowComposer) -> Void) {
        left += inset
        width -= inset + right
        content(&self)
        left -= inset
        width += inset + right
    }

    // MARK: Boxes

    public enum Alignment: Sendable { case leading, trailing, fill }

    /// Places content inside a shape. A shape that does not fill the column is as wide as its content.
    public mutating func box(_ kind: Decoration.Kind, padding: CGSize, align: Alignment = .fill,
                             _ content: (inout RowComposer) -> Void) {
        let marks = (lines.count, decorations.count, actions.count, slots.count, tables.count)
        let top = y
        y += padding.height
        inset(left: padding.width, right: padding.width, content)
        y += padding.height
        let right = max(
            lines[marks.0...].map { $0.x + $0.width }.max() ?? left, decorations[marks.1...].map(\.rect.maxX).max() ?? left,
            slots[marks.3...].map(\.rect.maxX).max() ?? left, actions[marks.2...].map(\.rect.maxX).max() ?? left)
        let boxWidth = align == .fill ? width : min(width, ceil(right - left) + padding.width)
        decorations.insert(Decoration(kind: kind, rect: CGRect(x: left, y: top, width: boxWidth, height: y - top)), at: marks.1)
        guard align == .trailing else { return }
        move(marks, by: left + width - (left + boxWidth))
    }

    private mutating func move(_ marks: (Int, Int, Int, Int, Int), by dx: CGFloat) {
        for i in lines.indices.dropFirst(marks.0) { lines[i].x += dx }
        for i in decorations.indices.dropFirst(marks.1) { decorations[i].rect.origin.x += dx }
        for i in actions.indices.dropFirst(marks.2) { actions[i].rect.origin.x += dx }
        for i in slots.indices.dropFirst(marks.3) { slots[i].rect.origin.x += dx }
        for i in tables.indices.dropFirst(marks.4) { tables[i].rect.origin.x += dx }
    }

    mutating func decorate(_ kind: Decoration.Kind, _ rect: CGRect) { decorations.append(Decoration(kind: kind, rect: rect)) }
    mutating func act(_ id: String, _ label: String, _ rect: CGRect) { actions.append(RowAction(id: id, label: label, rect: rect)) }

    // MARK: Views

    /// Leaves room for a view. A measured height replaces the given one.
    public mutating func slot(_ id: String, _ content: SlotContent, height: CGFloat, width slotWidth: CGFloat? = nil,
                              align: Alignment = .leading) {
        let size = CGSize(width: min(slotWidth ?? width, width), height: measured[id] ?? height)
        let x = align == .trailing ? left + width - size.width : left
        slots.append(Slot(id: id, content: content, rect: CGRect(origin: CGPoint(x: x, y: y), size: size)))
        y += size.height
    }

    // MARK: Markdown

    public mutating func add(_ blocks: [MarkdownBlock], ink: InkRole = .body) {
        var previous: MarkdownBlock.Kind?
        for block in blocks {
            if let previous { y += spacing(from: previous, to: block.kind) }
            previous = block.kind
            add(block, ink: ink)
        }
    }

    private mutating func add(_ block: MarkdownBlock, ink: InkRole) {
        let top = y
        let quote = ink == .body && block.isQuoted ? InkRole.secondary : ink
        inset(left: block.isQuoted ? 14 : 0) { column in
            switch block.kind {
            case .paragraph:
                column.place(column.style.attributed(block.text, size: column.style.bodySize, ink: quote))
            case .heading(let level):
                column.place(column.style.attributed(block.text, size: column.style.headingSize(level), bold: true,
                                                     ink: ink == .body ? .strong : ink))
            case .listItem(let marker, let depth):
                column.addItem(block.text, marker: marker, depth: depth, ink: quote)
            case .code(let language):
                column.addCode(String(block.text.characters), language: language)
            case .rule:
                column.y += 4
                column.decorate(.rule, CGRect(x: column.left, y: column.y, width: column.width, height: 1))
                column.y += 5
            case .table(let rows):
                column.addTable(rows)
            case .image(let url, let alt):
                column.addImage(url, alt: alt)
            }
        }
        if block.isQuoted { decorate(.quoteBar, CGRect(x: left, y: top, width: 3, height: y - top)) }
    }

    private func spacing(from previous: MarkdownBlock.Kind, to next: MarkdownBlock.Kind) -> CGFloat {
        if case .heading = next { return style.blockSpacing * 1.7 }
        if case .listItem = previous, case .listItem = next { return style.blockSpacing * 0.45 }
        return style.blockSpacing
    }

    private mutating func addItem(_ body: AttributedString, marker: String?, depth: Int, ink: InkRole) {
        let indent = style.bodySize * 1.55
        inset(left: CGFloat(depth) * indent) { column in
            guard let marker else {
                column.inset(left: indent) { $0.place($0.style.attributed(body, size: $0.style.bodySize, ink: ink)) }
                return
            }
            let top = column.y
            let label = column.style.plain(marker + "\u{A0}", size: column.style.bodySize, ink: ink == .body ? .secondary : ink)
            let labelWidth = CTLineGetTypographicBounds(CTLineCreateWithAttributedString(label), nil, nil, nil)
            column.inset(left: max(0, indent - 4 - labelWidth)) { $0.place(label) }
            column.y = top
            column.inset(left: indent) {
                $0.place($0.style.attributed(body, size: $0.style.bodySize, ink: ink), separator: "")
            }
        }
    }

    /// A code block with its language and a copy button on top.
    mutating func addCode(_ code: String, language: String?) {
        let id = "copy:\(text.length)"
        box(.codeBox, padding: CGSize(width: 12, height: 10)) { column in
            let top = column.y
            column.label(language?.lowercased() ?? "text", size: column.style.captionSize, ink: .faint)
            let icon = CGRect(x: column.left + column.width - 14, y: top - 1, width: 14, height: 14)
            column.decorate(.symbol("square.on.square", .secondary), icon)
            column.act(id, "Copy code", icon.insetBy(dx: -8, dy: -8))
            column.y += 7
            column.place(column.style.highlighted(code, language: language))
        }
        codes[id] = code
    }

    /// The code that each copy button copies.
    private(set) var codes: [String: String] = [:]

    private mutating func addImage(_ url: URL, alt: String) {
        let id = url.absoluteString
        guard url.scheme == "attachment", let file = attachments.first(where: { "attachment:" + $0.id == id || $0.id == url.host() }) else {
            var link = AttributedString(alt.isEmpty ? url.absoluteString : alt)
            if url.scheme == "https" || url.scheme == "http" { link.link = url }
            place(style.attributed(link, size: style.bodySize))
            return
        }
        addImage(file)
    }

    mutating func addImage(_ file: Attachment, align: Alignment = .leading) {
        let size = ImageSizes.shared.size(of: file.id)
        let limit = CGSize(width: min(width, 460), height: 340)
        let scale = size.map { min(limit.width / $0.width, limit.height / $0.height, 1) } ?? 1
        let shown = size.map { CGSize(width: max(48, $0.width * scale), height: max(32, $0.height * scale)) } ?? CGSize(width: 260, height: 180)
        slot("image:" + file.id, .image(file), height: ceil(shown.height), width: ceil(shown.width), align: align)
        if let rect = slots.last?.rect { act("file:" + file.id, "Open \(file.filename)", rect) }
    }

    // MARK: Tables

    private mutating func addTable(_ rows: [[AttributedString]]) {
        table(rows.enumerated().map { index, row in
            row.map { style.attributed($0, size: style.bodySize * 0.93, bold: index == 0) }
        })
    }

    private static let cellPadding: CGFloat = 10
    private static let narrowestColumn: CGFloat = 40

    /// Lays cells out in columns. The first row is the header. A table with more columns than fit goes on below, where
    /// the first column stands again.
    mutating func table(_ cells: [[NSAttributedString]], hasHeader: Bool = true) {
        let columns = cells.map(\.count).max() ?? 0
        let most = max(2, Int(width / (Self.narrowestColumn + Self.cellPadding * 2)))
        let whole = cells.map { $0.map(\.string) }
        guard columns > most else { return addPart(cells, of: whole, hasHeader: hasHeader) }
        for first in stride(from: 1, to: columns, by: most - 1) {
            if first > 1 { y += style.blockSpacing }
            addPart(cells.map { Array($0.prefix(1) + $0.dropFirst(first).prefix(most - 1)) }, of: whole, hasHeader: hasHeader)
        }
    }

    /// Copying a part copies the whole table.
    private mutating func addPart(_ cells: [[NSAttributedString]], of whole: [[String]], hasHeader: Bool) {
        let columns = cells.map(\.count).max() ?? 0
        guard columns > 0 else { return }
        let padding = Self.cellPadding
        let widths = columnWidths(cells, count: columns, available: width - padding * 2 * CGFloat(columns))
        let start = decorations.count
        let top = y
        let tableWidth = widths.reduce(0, +) + padding * 2 * CGFloat(columns)
        for (index, row) in cells.enumerated() {
            let rowTop = y
            var bottom = rowTop
            var x: CGFloat = 0
            for (column, cell) in row.enumerated() {
                y = rowTop + 6
                let outer = (left, width)
                left += x + padding
                width = widths[column]
                place(cell, separator: column == 0 ? "\n" : "\t")
                (left, width) = outer
                bottom = max(bottom, y + 6)
                x += widths[column] + padding * 2
            }
            y = bottom
            if index == 0, hasHeader { decorate(.tableHeader, CGRect(x: left, y: rowTop, width: tableWidth, height: bottom - rowTop)) }
            if index < cells.count - 1 { decorate(.rule, CGRect(x: left, y: bottom, width: tableWidth, height: 1)) }
        }
        let frame = CGRect(x: left, y: top, width: tableWidth, height: y - top)
        decorations.insert(Decoration(kind: .tableFrame, rect: frame), at: start)
        tables.append(RowTable(rect: frame, cells: whole))
    }

    /// A column that fits keeps its natural width. The others share what is left.
    private func columnWidths(_ cells: [[NSAttributedString]], count: Int, available: CGFloat) -> [CGFloat] {
        var natural = [CGFloat](repeating: 0, count: count)
        for row in cells {
            for (column, cell) in row.enumerated() {
                natural[column] = max(natural[column], ceil(CTLineGetTypographicBounds(CTLineCreateWithAttributedString(cell), nil, nil, nil)) + 1)
            }
        }
        var result = natural
        var left = max(available, CGFloat(count) * Self.narrowestColumn)
        var open = Array(natural.indices)
        while !open.isEmpty {
            let share = left / CGFloat(open.count)
            let fitting = open.filter { natural[$0] <= share }
            if fitting.isEmpty {
                for column in open { result[column] = floor(share) }
                break
            }
            for column in fitting { left -= natural[column] }
            open.removeAll { fitting.contains($0) }
        }
        return result
    }

    // MARK: Text

    /// One line that a selection skips, cut at the end of the column. Returns its area.
    @discardableResult
    mutating func label(_ string: String, size: CGFloat, bold: Bool = false, mono: Bool = false, ink: InkRole,
                        align: Alignment = .leading) -> CGRect {
        let full = CTLineCreateWithAttributedString(style.plain(string, size: size, bold: bold, mono: mono, ink: ink))
        let dots = CTLineCreateWithAttributedString(style.plain("…", size: size, bold: bold, mono: mono, ink: ink))
        let line = CTLineCreateTruncatedLine(full, max(width, 20), .end, dots) ?? full
        var ascent: CGFloat = 0, descent: CGFloat = 0
        let lineWidth = CTLineGetTypographicBounds(line, &ascent, &descent, nil)
        let x = align == .trailing ? left + width - lineWidth : left
        lines.append(TextLine(line: line, x: x, baseline: y + ascent, ascent: ascent, descent: descent, width: lineWidth,
                              range: 0..<0, shift: 0))
        let rect = CGRect(x: x, y: y, width: lineWidth, height: ceil(ascent + descent))
        y += rect.height
        return rect
    }

    /// Several labels on one line.
    mutating func labels(_ parts: [(text: String, bold: Bool, mono: Bool, ink: InkRole)], size: CGFloat, gap: CGFloat = 6) {
        let top = y
        var x: CGFloat = 0
        var bottom = y
        for part in parts where !part.text.isEmpty && x < width - 20 {
            y = top
            inset(left: x) { x += $0.label(part.text, size: size, bold: part.bold, mono: part.mono, ink: part.ink).width + gap }
            bottom = max(bottom, y)
        }
        y = bottom
    }

    mutating func place(_ string: NSAttributedString, separator: String = "\n") {
        if text.length > 0 { text.append(NSAttributedString(string: separator)) }
        let start = text.length
        text.append(string)
        string.enumerateAttribute(.target, in: NSRange(location: 0, length: string.length)) { value, range, _ in
            guard let url = value as? URL else { return }
            links.append((start + range.location..<start + range.location + range.length, url))
        }
        let typesetter = CTTypesetterCreateWithAttributedString(string)
        let limit = max(width, 20)
        var gap: CGFloat = 0
        var index = 0
        while index < string.length {
            let count = max(1, CTTypesetterSuggestLineBreak(typesetter, index, limit))
            let line = CTTypesetterCreateLine(typesetter, CFRange(location: index, length: count))
            var ascent: CGFloat = 0, descent: CGFloat = 0
            let lineWidth = CTLineGetTypographicBounds(line, &ascent, &descent, nil) - CTLineGetTrailingWhitespaceWidth(line)
            let flush = Self.isRightToLeft(line) ? CTLineGetPenOffsetForFlush(line, 1, limit) : 0
            lines.append(TextLine(line: line, x: left + flush, baseline: y + ascent, ascent: ascent, descent: descent,
                                  width: lineWidth, range: start + index..<start + index + count, shift: start))
            gap = (ascent + descent) * style.lineHeight * 0.85
            y += ceil(ascent + descent + gap)
            index += count
        }
        if string.length > 0 { y -= floor(gap) }
    }

    private static func isRightToLeft(_ line: CTLine) -> Bool {
        guard let runs = CTLineGetGlyphRuns(line) as? [CTRun], !runs.isEmpty else { return false }
        return runs.allSatisfy { CTRunGetStatus($0).contains(.rightToLeft) }
    }
}
