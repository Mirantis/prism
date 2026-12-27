import AppKit
import CoreText

/// One line of text in a chart. It is set once, for its width and for drawing.
@MainActor
struct ChartLabel {
    static let small = CTFontCreateUIFontForLanguage(.system, 11, nil)!
    static let reading = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .regular) as CTFont
    static let title = NSFont.systemFont(ofSize: 13, weight: .semibold) as CTFont

    let width: CGFloat
    private let line: CTLine
    private let ascent: CGFloat

    init(_ text: String, _ font: CTFont, _ color: CGColor, room: CGFloat = .infinity) {
        let attributes = [kCTFontAttributeName: font, kCTForegroundColorAttributeName: color] as CFDictionary
        let whole = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, text as CFString, attributes))
        var line = whole
        var width = CTLineGetTypographicBounds(whole, nil, nil, nil)
        if width > room {
            let end = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, "…" as CFString, attributes))
            line = CTLineCreateTruncatedLine(whole, max(room, 12), .end, end) ?? end
            width = CTLineGetTypographicBounds(line, nil, nil, nil)
        }
        (self.line, self.width, ascent) = (line, ceil(width), CTFontGetAscent(font))
    }

    init(_ text: String, _ color: CGColor, room: CGFloat = .infinity) { self.init(text, Self.small, color, room: room) }

    /// Draws the line with its top left corner at a point of a context whose origin is at the top left.
    func draw(_ context: CGContext, _ x: CGFloat, _ y: CGFloat) {
        context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        context.textPosition = CGPoint(x: x, y: y + ascent)
        CTLineDraw(line, context)
    }
}
