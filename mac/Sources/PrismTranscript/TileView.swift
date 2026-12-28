import AppKit
import PrismText

/// A strip of the conversation with a fixed height. A strip is the largest thing that is ever drawn at
/// once, so one very long message costs no more memory than a short one.
@MainActor
final class TileView: NSView {
    static let height: CGFloat = 256

    /// Everything the strip shows. It draws again only when this changes.
    struct Content: Equatable {
        struct Part: Equatable {
            let layout: ObjectIdentifier
            let top: CGFloat
            let selection: Range<Int>?
            let matches: [Range<Int>]
            let current: Range<Int>?
        }
        var parts: [Part] = []
        var theme = 0
    }

    private(set) var content = Content()
    private var layouts: [RowLayout] = []
    private var painter: TranscriptPainter?
    private var margin: CGFloat = 0
    var index = -1

    override var isFlipped: Bool { true }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        clipsToBounds = true
        layer?.contentsFormat = .RGBA8Uint
        layerContentsRedrawPolicy = .onSetNeedsDisplay
    }

    required init?(coder: NSCoder) { nil }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func isAccessibilityElement() -> Bool { false }

    func show(_ content: Content, layouts: [RowLayout], painter: TranscriptPainter, margin: CGFloat) {
        guard content != self.content || margin != self.margin else { return }
        self.content = content
        self.layouts = layouts
        self.painter = painter
        self.margin = margin
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext, let painter else { return }
        for (part, layout) in zip(content.parts, layouts) {
            context.saveGState()
            context.translateBy(x: margin, y: part.top)
            painter.draw(
                layout, in: context, from: -part.top, to: bounds.height - part.top,
                selection: part.selection.map(layout.rects(for:)) ?? [], matches: part.matches.flatMap(layout.rects(for:)),
                current: part.current.map(layout.rects(for:)) ?? [])
            context.restoreGState()
        }
    }
}
