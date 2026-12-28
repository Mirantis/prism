import AppKit
import PrismText
import PrismUI

/// Draws a row's shapes and text with the colours of a theme.
@MainActor
public struct TranscriptPainter {
    public var theme: Theme
    private let inks: [CGColor]
    /// Different for each theme, so a strip can tell that its colours changed.
    let key: Int

    public init(theme: Theme) {
        self.theme = theme
        key = theme.hashValue
        inks = InkRole.allCases.map { theme.ink($0).cgColor }
    }

    /// `context` is flipped and its origin is the row's top left corner.
    public func draw(_ layout: RowLayout, in context: CGContext, from top: CGFloat, to bottom: CGFloat,
                     selection: [CGRect] = [], matches: [CGRect] = [], current: [CGRect] = []) {
        for shape in layout.decorations where shape.rect.maxY >= top - 2 && shape.rect.minY <= bottom + 2 { draw(shape, in: context) }
        fill(matches, theme.warn.mixed(theme.background, 0.6), in: context)
        fill(current, theme.warn, in: context)
        if !selection.isEmpty {
            context.setFillColor(NSColor.selectedTextBackgroundColor.withAlphaComponent(0.75).cgColor)
            selection.forEach { context.fill($0) }
        }
        layout.drawText(in: context, from: top, to: bottom, colors: { inks[$0.rawValue] }, codeSpan: theme.band.cgColor)
    }

    private func fill(_ rects: [CGRect], _ color: RGB, in context: CGContext) {
        context.setFillColor(color.cgColor)
        for rect in rects { rounded(rect.insetBy(dx: -1, dy: -1), 3, in: context) }
    }

    private func rounded(_ rect: CGRect, _ radius: CGFloat, in context: CGContext) {
        context.addPath(path(rect, radius))
        context.fillPath()
    }

    private func path(_ rect: CGRect, _ radius: CGFloat) -> CGPath {
        let limit = min(radius, rect.width / 2, rect.height / 2)
        return CGPath(roundedRect: rect, cornerWidth: limit, cornerHeight: limit, transform: nil)
    }

    private func outline(_ rect: CGRect, _ radius: CGFloat, _ color: RGB, in context: CGContext) {
        context.setStrokeColor(color.cgColor)
        context.setLineWidth(1)
        context.addPath(path(rect.insetBy(dx: 0.5, dy: 0.5), radius))
        context.strokePath()
    }

    private func draw(_ shape: Decoration, in context: CGContext) {
        switch shape.kind {
        case .ownBubble:
            context.setFillColor(theme.fill.cgColor)
            rounded(shape.rect, 16, in: context)
        case .otherBubble:
            context.setFillColor(theme.band.cgColor)
            rounded(shape.rect, 16, in: context)
        case .card, .note:
            context.setFillColor(theme.card.cgColor)
            rounded(shape.rect, 12, in: context)
            outline(shape.rect, 12, theme.border, in: context)
        case .errorNote:
            context.setFillColor(theme.background.mixed(theme.err, 0.1).cgColor)
            rounded(shape.rect, 12, in: context)
            outline(shape.rect, 12, theme.background.mixed(theme.err, 0.4), in: context)
        case .codeBox:
            context.setFillColor((theme.isLight ? theme.background.mixed(.black, 0.035) : theme.background.mixed(.black, 0.22)).cgColor)
            rounded(shape.rect, 10, in: context)
            outline(shape.rect, 10, theme.border, in: context)
        case .quoteBar:
            context.setFillColor(theme.border.mixed(theme.accent, 0.35).cgColor)
            rounded(shape.rect, 1.5, in: context)
        case .rule:
            context.setFillColor(theme.border.cgColor)
            context.fill(shape.rect)
        case .tableFrame: outline(shape.rect, 8, theme.border, in: context)
        case .tableHeader:
            context.setFillColor(theme.band.cgColor)
            context.addPath(topRounded(shape.rect, 8))
            context.fillPath()
        case .chip:
            context.setFillColor(theme.band.cgColor)
            rounded(shape.rect, shape.rect.height / 2, in: context)
        case .dot(let ink):
            context.setFillColor(inks[ink.rawValue])
            context.fillEllipse(in: shape.rect)
        case .symbol(let name, let ink): SymbolCache.shared.draw(name, in: shape.rect, color: theme.ink(ink), context: context)
        }
    }

    private func topRounded(_ rect: CGRect, _ radius: CGFloat) -> CGPath {
        let path = CGMutablePath()
        path.move(to: CGPoint(x: rect.minX, y: rect.maxY))
        path.addArc(tangent1End: CGPoint(x: rect.minX, y: rect.minY), tangent2End: CGPoint(x: rect.maxX, y: rect.minY), radius: radius)
        path.addArc(tangent1End: CGPoint(x: rect.maxX, y: rect.minY), tangent2End: CGPoint(x: rect.maxX, y: rect.maxY), radius: radius)
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}

/// System symbols in one colour each, ready to draw.
@MainActor
final class SymbolCache {
    static let shared = SymbolCache()
    private struct Key: Hashable { let name: String; let color: RGB; let size: CGFloat }
    private var images: [Key: NSImage] = [:]

    func draw(_ name: String, in rect: CGRect, color: RGB, context: CGContext) {
        guard let image = image(name, size: rect.height, color: color) else { return }
        let scale = min(rect.width / image.size.width, rect.height / image.size.height)
        let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
        let target = CGRect(x: rect.midX - size.width / 2, y: rect.midY - size.height / 2, width: size.width, height: size.height)
        let previous = NSGraphicsContext.current
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
        image.draw(in: target, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        NSGraphicsContext.current = previous
    }

    private func image(_ name: String, size: CGFloat, color: RGB) -> NSImage? {
        let key = Key(name: name, color: color, size: size)
        if let image = images[key] { return image }
        let configuration = NSImage.SymbolConfiguration(pointSize: size, weight: .medium).applying(.init(paletteColors: [color.nsColor]))
        guard let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(configuration) else { return nil }
        images[key] = image
        return image
    }
}
