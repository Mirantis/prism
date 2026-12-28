import CoreText
import Foundation

extension RowLayout {
    /// Draws the lines between two heights into a flipped context.
    public func drawText(in context: CGContext, from top: CGFloat = -.infinity, to bottom: CGFloat = .infinity,
                         colors: (InkRole) -> CGColor, codeSpan: CGColor) {
        context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        for line in lines where line.bottom >= top && line.top <= bottom {
            var x = line.x
            for run in CTLineGetGlyphRuns(line.line) as! [CTRun] {
                let attributes = CTRunGetAttributes(run) as! [NSAttributedString.Key: Any]
                let ink = colors(InkRole(rawValue: attributes[.ink] as? Int ?? 0) ?? .body)
                let width = CTRunGetTypographicBounds(run, CFRange(), nil, nil, nil)
                if attributes[.codeSpan] != nil {
                    context.setFillColor(codeSpan)
                    let box = CGRect(x: x - 2, y: line.top - 1, width: width + 4, height: line.bottom - line.top + 2)
                    context.addPath(CGPath(roundedRect: box, cornerWidth: 4, cornerHeight: 4, transform: nil))
                    context.fillPath()
                }
                context.setFillColor(ink)
                context.textPosition = CGPoint(x: line.x, y: line.baseline)
                CTRunDraw(run, context, CFRange())
                if attributes[.target] != nil {
                    context.saveGState()
                    context.setAlpha(0.45)
                    context.fill(CGRect(x: x, y: line.baseline + 2, width: width, height: 1))
                    context.restoreGState()
                }
                if attributes[.strike] != nil {
                    context.fill(CGRect(x: x, y: line.baseline - line.ascent * 0.3, width: width, height: 1))
                }
                x += width
            }
        }
    }

    /// A part of the text with fonts and links that other apps understand.
    public func rich(_ range: Range<Int>) -> NSAttributedString {
        let part = NSMutableAttributedString(
            attributedString: attributed.attributedSubstring(from: NSRange(location: range.lowerBound, length: range.count)))
        let all = NSRange(location: 0, length: part.length)
        part.enumerateAttributes(in: all) { attributes, range, _ in
            var kept: [NSAttributedString.Key: Any] = [:]
            // What separates two blocks has no font.
            if let font = attributes[.ctFont] { kept[NSAttributedString.Key("NSFont")] = font }
            if let url = attributes[.target] { kept[NSAttributedString.Key("NSLink")] = url }
            if attributes[.strike] != nil { kept[NSAttributedString.Key("NSStrikethrough")] = 1 }
            part.setAttributes(kept, range: range)
        }
        return part
    }
}
