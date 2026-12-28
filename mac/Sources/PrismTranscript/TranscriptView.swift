import AppKit
import PrismText
import PrismUI

/// A view that a row holds, such as a chart or a question card.
@MainActor
public protocol SlotView: NSView {
    /// Shows new content. False when the view cannot show it, and then it is as it was.
    func show(_ content: SlotContent) -> Bool
    /// True for a view that holds nothing of the person's, so it can show other content when it is far from the screen.
    var isReusable: Bool { get }
}

/// A conversation. It lays out its rows itself and draws them in strips.
@MainActor
public final class TranscriptView: NSScrollView {
    public struct Handlers {
        public var action: (String) -> Void = { _ in }
        public var link: (URL) -> Void = { _ in }
        public var nearTop: () -> Void = {}
        public var following: (Bool) -> Void = { _ in }
        /// What a button gives when the person drags it out, and the items it adds to the menu.
        public var drag: (String) -> (any NSPasteboardWriting)? = { _ in nil }
        public var menu: (String) -> [(title: String, run: () -> Void)] = { _ in [] }
        public var makeSlot: (Slot) -> (any SlotView)? = { _ in nil }
        public init() {}
    }

    public var handlers = Handlers()
    let document = TranscriptDocument()
    private var isFollowing = true
    private var correction: CGFloat?

    /// Shows the first rows at the start, as a page does, and not the last ones, as a conversation does.
    public var opensAtTop = false

    /// The widest a line of text gets.
    public var maximumWidth: CGFloat = 720 { didSet { if oldValue != maximumWidth { relayout() } } }
    public var style = TextStyle() { didSet { if oldValue != style { relayout() } } }
    public var theme: Theme = .dark { didSet { if oldValue != theme { document.painter = TranscriptPainter(theme: theme); tile() } } }

    /// What covers the conversation's top and bottom, such as the toolbar and the composer.
    public var cover: (top: CGFloat, bottom: CGFloat) = (0, 0) {
        didSet {
            guard oldValue != cover else { return }
            let follow = isFollowing
            contentInsets = NSEdgeInsets(top: cover.top, left: 0, bottom: cover.bottom, right: 0)
            scrollerInsets = NSEdgeInsets(top: 0, left: 0, bottom: 0, right: 0)
            if follow { scrollToEnd(animated: false) }
        }
    }

    public init() {
        super.init(frame: .zero)
        drawsBackground = false
        hasVerticalScroller = true
        scrollerStyle = .overlay
        autohidesScrollers = true
        automaticallyAdjustsContentInsets = false
        contentView.drawsBackground = false
        contentView.postsBoundsChangedNotifications = true
        document.transcript = self
        documentView = document
        NotificationCenter.default.addObserver(self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: contentView)
    }

    required init?(coder: NSCoder) { nil }

    // MARK: Rows

    public var rows: [TranscriptRow] { document.stack.entries.map(\.row) }

    /// Shows rows. A reader at the end follows new ones; a reader further up keeps their place.
    public func show(_ rows: [TranscriptRow], animated: Bool = true) {
        let old = document.stack
        guard rows != old.entries.map(\.row) else { return }
        let wasEmpty = old.entries.isEmpty
        let anchor = readingPosition
        let follow = isFollowing && !opensAtTop
        document.set(rows, layouts(for: rows, reusing: old))
        guard !wasEmpty else { return opensAtTop ? jumpToStart() : scrollToEnd(animated: false) }
        let last = rows.last { $0.message != nil }
        let isNew = last.map { old.index(of: $0.id) == nil } ?? false
        let isOwn = isNew && last?.side == .own
        if follow || isOwn {
            scrollToNewest(from: old, animated: animated)
        } else if let anchor {
            restore(anchor)
        }
    }

    private func layouts(for rows: [TranscriptRow], reusing old: RowStack) -> [RowLayout] {
        let width = document.columnWidth
        var result = [RowLayout?](repeating: nil, count: rows.count)
        var missing: [(Int, TranscriptRow)] = []
        for (index, row) in rows.enumerated() {
            if let entry = old.entry(row.id), entry.row == row, entry.layout.width == width { result[index] = entry.layout } else { missing.append((index, row)) }
        }
        let made = LayoutPass.run(missing.map(\.1), width: width, style: style, measured: document.measured)
        for ((index, _), layout) in zip(missing, made) { result[index] = layout }
        return result.map { $0! }
    }

    private func relayout() {
        guard !document.stack.entries.isEmpty else { return }
        let rows = document.stack.entries.map(\.row)
        let anchor = readingPosition
        let follow = isFollowing
        document.set(rows, LayoutPass.run(rows, width: document.columnWidth, style: style, measured: document.measured))
        if follow { scrollToEnd(animated: false) } else if let anchor { restore(anchor) }
    }

    /// Gives one view its real height.
    public func measured(_ slot: String, height: CGFloat) {
        let height = ceil(height)
        guard document.measured[slot] != height else { return }
        document.measured[slot] = height
        relayoutRow { $0.slots.contains { $0.id == slot && $0.rect.height != height } }
    }

    /// Lays a message out again after one of its images got its size.
    public func imageSized(_ attachment: String) { relayoutRow { $0.slots.contains { $0.id == "image:" + attachment } } }

    private func relayoutRow(where matches: (RowLayout) -> Bool) {
        let entries = document.stack.entries
        guard entries.contains(where: { matches($0.layout) }) else { return }
        let anchor = readingPosition
        let follow = isFollowing
        let layouts = entries.map { entry in
            matches(entry.layout) ? entry.row.layout(width: document.columnWidth, style: style, measured: document.measured) : entry.layout
        }
        document.set(entries.map(\.row), layouts)
        if follow { scrollToEnd(animated: false) } else if let anchor { restore(anchor) }
    }

    // MARK: Position

    /// The row at the top of the view and how far it is scrolled past.
    public struct ReadingPosition: Codable, Hashable, Sendable {
        public var row: String
        public var offset: CGFloat

        public init(row: String, offset: CGFloat) { (self.row, self.offset) = (row, offset) }
    }

    var visibleTop: CGFloat { contentView.bounds.minY + contentInsets.top }
    var visibleBottom: CGFloat { contentView.bounds.maxY - contentInsets.bottom }
    private var endOffset: CGFloat { max(document.frame.height + contentInsets.bottom - contentView.bounds.height, -contentInsets.top) }

    public var readingPosition: ReadingPosition? {
        guard let index = document.stack.index(at: visibleTop) else { return nil }
        let entry = document.stack.entries[index]
        return ReadingPosition(row: entry.row.id, offset: visibleTop - entry.top)
    }

    public var isAtEnd: Bool { isFollowing }
    /// How tall the whole conversation is.
    public var contentHeight: CGFloat { document.frame.height }

    /// False when the row is not there.
    @discardableResult
    public func restore(_ position: ReadingPosition) -> Bool {
        guard let entry = document.stack.entry(position.row) else { return false }
        jump(to: entry.top + position.offset - contentInsets.top)
        updateFollowing()
        return true
    }

    public func scrollToEnd(animated: Bool) {
        isFollowing = true
        handlers.following(true)
        move(to: endOffset, animated: animated)
    }

    /// Shows a new message from its first line when it is taller than the view.
    private func scrollToNewest(from old: RowStack, animated: Bool) {
        let firstNew = document.stack.entries.first { old.index(of: $0.row.id) == nil && $0.row.message != nil }
        let top = firstNew.map { $0.top - contentInsets.top - 8 } ?? .infinity
        if top < endOffset - 1 {
            move(to: top, animated: animated)
            if !animated { updateFollowing() }
        } else {
            scrollToEnd(animated: animated)
        }
    }

    private func jumpToStart() {
        isFollowing = false
        jump(to: -contentInsets.top)
    }

    public func reveal(row: String, animated: Bool = true) {
        guard let entry = document.stack.entry(row) else { return }
        move(to: entry.top - contentInsets.top - 60, animated: animated)
    }

    func reveal(_ rect: CGRect) {
        guard rect.minY < visibleTop + 20 || rect.maxY > visibleBottom - 20 else { return }
        move(to: rect.midY - contentInsets.top - (visibleBottom - visibleTop) / 3, animated: false)
    }

    private func move(to offset: CGFloat, animated: Bool) {
        let target = NSPoint(x: 0, y: min(max(offset, -contentInsets.top), endOffset))
        guard animated, window?.isVisible == true, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return jump(to: target.y) }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.28
            context.timingFunction = CAMediaTimingFunction(controlPoints: 0.22, 1, 0.36, 1)
            contentView.animator().setBoundsOrigin(target)
        }
    }

    private func jump(to offset: CGFloat) {
        let y = min(max(offset, -contentInsets.top), endOffset)
        contentView.setBoundsOrigin(NSPoint(x: 0, y: y))
        reflectScrolledClipView(contentView)
        tile()
    }

    @objc private func scrolled() {
        updateFollowing()
        document.arrange(scrolling: true)
        if visibleTop < 900, !document.stack.entries.isEmpty { handlers.nearTop() }
    }

    private func updateFollowing() {
        let next = !opensAtTop && contentView.bounds.minY >= endOffset - 48
        guard next != isFollowing else { return }
        isFollowing = next
        handlers.following(next)
    }

    public override func tile() {
        super.tile()
        document.fit(contentView.bounds.width)
    }

    public override func setFrameSize(_ newSize: NSSize) {
        let follow = isFollowing
        let anchor = readingPosition
        let width = document.columnWidth
        super.setFrameSize(newSize)
        document.fit(contentView.bounds.width)
        if document.columnWidth != width {
            isFollowing = follow
            relayoutKeeping(anchor, follow)
        } else if follow {
            jump(to: endOffset)
        }
    }

    private func relayoutKeeping(_ anchor: ReadingPosition?, _ follow: Bool) {
        let rows = document.stack.entries.map(\.row)
        guard !rows.isEmpty else { return }
        document.set(rows, LayoutPass.run(rows, width: document.columnWidth, style: style, measured: document.measured))
        if follow { jump(to: endOffset) } else if let anchor { restore(anchor) }
    }

    // MARK: Find

    public var matchCount: Int { document.matches.count }
    /// From 1, or 0 when there is none.
    public var currentMatch: Int { document.current.map { $0 + 1 } ?? 0 }

    /// Marks each match and shows the one nearest to the end. Returns how many there are.
    @discardableResult
    public func find(_ text: String) -> Int {
        document.find(text)
        document.current = matchCount > 0 ? matchCount - 1 : nil
        showMatch()
        return matchCount
    }

    public func findNext(_ step: Int) {
        guard matchCount > 0 else { return }
        document.current = ((document.current ?? 0) + step + matchCount) % matchCount
        showMatch()
    }

    private func showMatch() {
        document.arrange()
        if let rect = document.currentRect { reveal(rect) }
    }

    // MARK: Text

    /// A selection is copied as soon as it is made.
    public var copiesSelection: Bool {
        get { document.copiesSelection }
        set { document.copiesSelection = newValue }
    }

    public var selectedText: String { document.selectedText }
    public var focusTarget: NSView { document }
    public override var acceptsFirstResponder: Bool { false }
}

/// A row as text, for tests that read the screen.
public struct RowDescription: Sendable {
    public let id: String
    public let speaker: String
    public let text: String
    public let actions: [(id: String, label: String)]
    public let isVisible: Bool
}

extension TranscriptView {
    public var descriptions: [RowDescription] {
        document.stack.entries.map { entry in
            RowDescription(id: entry.row.id, speaker: entry.row.speaker, text: [entry.row.label ?? entry.layout.text, entry.row.failure].compactMap { $0 }.joined(separator: "\n"), actions: entry.layout.actions.map { ($0.id, $0.label) },
                           isVisible: entry.top < visibleBottom && entry.top + entry.layout.height > visibleTop)
        }
    }

    /// Copies the last table, as its menu does. False when there is none.
    public func copyLastTable() -> Bool {
        guard let table = document.stack.entries.lazy.compactMap(\.layout.tables.last).last else { return false }
        Clipboard.copy(table.text, table: true)
        return true
    }

    /// Does what a click on a button of a row does. False when no row has it.
    public func perform(_ action: String) -> Bool {
        for entry in document.stack.entries {
            guard let found = entry.layout.actions.first(where: { $0.id == action }) else { continue }
            document.perform(found, in: entry)
            return true
        }
        return false
    }
}
