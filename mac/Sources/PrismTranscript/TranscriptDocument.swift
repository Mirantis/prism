import AppKit
import PrismText
import PrismUI
import UniformTypeIdentifiers

/// The scrolling part of a conversation: its strips, its views, and what the pointer and keyboard do.
@MainActor
final class TranscriptDocument: NSView, NSDraggingSource {
    weak var transcript: TranscriptView?
    var stack = RowStack()
    var measured: [String: CGFloat] = [:]
    var painter = TranscriptPainter(theme: .dark)
    var selection: TextSelection?
    var current: Int?
    private(set) var matches: [(row: String, range: Range<Int>)] = []
    private var matchesByRow: [String: [Range<Int>]] = [:]
    private var searched = ""
    private(set) var columnWidth: CGFloat = 720
    private var columnX: CGFloat = 0
    private var tiles: [TileView] = []
    private var slotViews: [String: any SlotView] = [:]
    /// Views that left the screen and can show something else. That is faster than a new one.
    private var spareViews: [any SlotView] = []
    private var elements: [String: RowElement] = [:]
    private var dragUnit: DragUnit = .character
    private var pressed: RowAction?
    private var pressPoint = CGPoint.zero
    private static let margin: CGFloat = 24

    private enum DragUnit { case character, word(Range<Int>), block(Range<Int>) }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override var isOpaque: Bool { false }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        setAccessibilityRole(.list)
        setAccessibilityLabel("Conversation")
        setAccessibilityIdentifier("transcript")
    }

    required init?(coder: NSCoder) { nil }

    // MARK: Layout

    func fit(_ width: CGFloat) {
        guard let transcript, width > 0 else { return }
        columnWidth = max(200, min(transcript.maximumWidth, floor(width - Self.margin * 2)))
        columnX = floor((width - columnWidth) / 2)
        let size = NSSize(width: width, height: max(stack.height + 8, 1))
        if frame.size != size { setFrameSize(size) }
        arrange()
    }

    func set(_ rows: [TranscriptRow], _ layouts: [RowLayout]) {
        stack.set(Array(zip(rows, layouts)))
        elements = elements.filter { stack.index(of: $0.key) != nil }
        let live = Set(layouts.flatMap { $0.slots.map(\.id) })
        for (id, view) in slotViews where !live.contains(id) {
            view.removeFromSuperview()
            slotViews[id] = nil
        }
        if let selection, stack.index(of: selection.anchor.row) == nil || stack.index(of: selection.focus.row) == nil { self.selection = nil }
        if !searched.isEmpty { find(searched) }
        setFrameSize(NSSize(width: frame.width, height: max(stack.height + 8, 1)))
        arrange()
    }

    /// Places the strips and the views that are near the visible part. Scrolling alone changes no strip that
    /// is in place already.
    func arrange(scrolling: Bool = false) {
        guard let clip = transcript?.contentView.bounds, clip.width > 0 else { return }
        let ahead = TileView.height * 1.5
        let first = max(0, Int(floor((clip.minY - ahead) / TileView.height)))
        let last = max(first, Int(floor((clip.maxY + ahead) / TileView.height)))
        let wanted = Set(first...last)
        // What is outside the visible part can wait, so a frame of a scroll prepares one strip or one view of it.
        var spare = 1
        var free = tiles.filter { !wanted.contains($0.index) }
        let placed = Dictionary(uniqueKeysWithValues: tiles.filter { wanted.contains($0.index) }.map { ($0.index, $0) })
        for index in first...last {
            let isVisible = CGFloat(index + 1) * TileView.height > clip.minY && CGFloat(index) * TileView.height < clip.maxY
            if placed[index] == nil, !isVisible {
                guard spare > 0 else { continue }
                spare -= 1
            }
            let tile = placed[index] ?? free.popLast() ?? makeTile()
            tile.index = index
            let frame = CGRect(x: columnX - Self.margin, y: CGFloat(index) * TileView.height, width: columnWidth + Self.margin * 2, height: TileView.height)
            if tile.frame != frame { tile.frame = frame }
            if !scrolling || placed[index] == nil { fill(tile) }
        }
        arrangeSlots(around: clip, spare: scrolling ? spare : .max)
    }

    private func makeTile() -> TileView {
        let tile = TileView()
        tiles.append(tile)
        addSubview(tile, positioned: .below, relativeTo: nil)
        return tile
    }

    private func fill(_ tile: TileView) {
        let top = tile.frame.minY
        var content = TileView.Content(theme: painter.key)
        var layouts: [RowLayout] = []
        for index in stack.indexes(from: top, to: tile.frame.maxY) {
            let entry = stack.entries[index]
            let isCurrentRow = current.map { matches[$0].row == entry.row.id } ?? false
            content.parts.append(.init(
                layout: ObjectIdentifier(entry.layout), top: entry.top - top, selection: selection?.range(in: index, of: stack),
                matches: matchesByRow[entry.row.id] ?? [], current: isCurrentRow ? matches[current!].range : nil))
            layouts.append(entry.layout)
        }
        tile.show(content, layouts: layouts, painter: painter, margin: Self.margin)
    }

    private func arrangeSlots(around clip: CGRect, spare: Int) {
        var near: Set<String> = []
        var spare = spare
        for index in stack.indexes(from: clip.minY - clip.height, to: clip.maxY + clip.height) {
            let entry = stack.entries[index]
            for slot in entry.layout.slots {
                near.insert(slot.id)
                let frame = slot.rect.offsetBy(dx: columnX, dy: entry.top)
                if slotViews[slot.id] == nil, frame.maxY <= clip.minY || frame.minY >= clip.maxY {
                    guard spare > 0 else { continue }
                    spare -= 1
                }
                let view = slotView(for: slot)
                if view?.superview !== self, let view { addSubview(view) }
                if view?.frame != frame { view?.frame = frame }
            }
        }
        for (id, view) in slotViews where !near.contains(id) && view.superview != nil {
            view.removeFromSuperview()
            guard view.isReusable else { continue }
            slotViews[id] = nil
            if spareViews.count < 12 { spareViews.append(view) }
        }
    }

    private func slotView(for slot: Slot) -> (any SlotView)? {
        if let view = slotViews[slot.id], view.show(slot.content) { return view }
        slotViews[slot.id]?.removeFromSuperview()
        let spare = spareViews.firstIndex { $0.show(slot.content) }.map { spareViews.remove(at: $0) }
        let view = spare ?? transcript?.handlers.makeSlot(slot)
        slotViews[slot.id] = view
        return view
    }

    // MARK: Find

    func find(_ text: String) {
        searched = text
        matches = []
        guard !text.isEmpty else {
            matchesByRow = [:]
            current = nil
            return
        }
        for entry in stack.entries {
            let content = entry.layout.text as NSString
            var start = 0
            while start < content.length {
                let found = content.range(of: text, options: [.caseInsensitive, .diacriticInsensitive], range: NSRange(location: start, length: content.length - start))
                guard found.length > 0 else { break }
                matches.append((entry.row.id, found.location..<found.location + found.length))
                start = found.location + found.length
            }
        }
        matchesByRow = Dictionary(grouping: matches, by: \.row).mapValues { $0.map(\.range) }
        if let current, current >= matches.count { self.current = matches.isEmpty ? nil : matches.count - 1 }
    }

    var currentRect: CGRect? {
        guard let current, let entry = stack.entry(matches[current].row) else { return nil }
        return entry.layout.rects(for: matches[current].range).first?.offsetBy(dx: columnX, dy: entry.top)
    }

    // MARK: Pointer

    private func hit(_ event: NSEvent) -> (entry: RowStack.Entry, point: CGPoint)? { hit(convert(event.locationInWindow, from: nil)) }

    private func hit(_ point: CGPoint) -> (entry: RowStack.Entry, point: CGPoint)? {
        guard let index = stack.index(at: point.y) else { return nil }
        let entry = stack.entries[index]
        return (entry, CGPoint(x: point.x - columnX, y: point.y - entry.top))
    }

    private func position(_ point: CGPoint) -> TextPosition? {
        guard let hit = hit(point) else { return nil }
        if hit.point.y > hit.entry.layout.height { return TextPosition(row: hit.entry.row.id, index: hit.entry.layout.length) }
        return TextPosition(row: hit.entry.row.id, index: hit.entry.layout.index(at: hit.point))
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        let point = convert(event.locationInWindow, from: nil)
        pressPoint = point
        pressed = nil
        guard let hit = hit(point) else { return }
        if event.clickCount == 1, let action = hit.entry.layout.action(at: hit.point) {
            pressed = action
            return
        }
        guard let caret = position(point) else { return }
        dragUnit = .character
        switch event.clickCount {
        case 2:
            let word = hit.entry.layout.word(at: caret.index)
            dragUnit = .word(word)
            select(caret.row, word)
        case 3...:
            let block = hit.entry.layout.block(at: caret.index)
            dragUnit = .block(block)
            select(caret.row, block)
        default:
            if event.modifierFlags.contains(.shift), selection != nil { selection?.focus = caret } else { selection = TextSelection(anchor: caret, focus: caret) }
        }
        arrange()
    }

    private func select(_ row: String, _ range: Range<Int>) {
        selection = TextSelection(anchor: .init(row: row, index: range.lowerBound), focus: .init(row: row, index: range.upperBound))
    }

    override func mouseDragged(with event: NSEvent) {
        if let pressed { return dragOut(pressed, event) }
        guard selection != nil else { return }
        autoscroll(with: event)
        guard let caret = position(convert(event.locationInWindow, from: nil)), let layout = stack.entry(caret.row)?.layout else { return }
        switch dragUnit {
        case .character: selection?.focus = caret
        case .word(let start): extend(start, to: caret, by: layout.word(at: caret.index))
        case .block(let start): extend(start, to: caret, by: layout.block(at: caret.index))
        }
        arrange()
    }

    private func dragOut(_ action: RowAction, _ event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        guard hypot(point.x - pressPoint.x, point.y - pressPoint.y) > 4, let content = transcript?.handlers.drag(action.id) else { return }
        pressed = nil
        let item = NSDraggingItem(pasteboardWriter: content)
        let icon = NSWorkspace.shared.icon(for: (content as? NSFilePromiseProvider).flatMap { UTType($0.fileType) } ?? .data)
        item.setDraggingFrame(NSRect(x: point.x - 24, y: point.y - 24, width: 48, height: 48), contents: icon)
        beginDraggingSession(with: [item], event: event, source: self)
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation { .copy }

    /// Grows a word or block selection by whole units, in either direction.
    private func extend(_ start: Range<Int>, to caret: TextPosition, by unit: Range<Int>) {
        guard let row = selection?.anchor.row, let a = stack.index(of: row), let b = stack.index(of: caret.row) else { return }
        let isBackward = (b, caret.index) < (a, start.lowerBound)
        selection = TextSelection(anchor: .init(row: row, index: isBackward ? start.upperBound : start.lowerBound),
                                  focus: .init(row: caret.row, index: isBackward ? unit.lowerBound : max(unit.upperBound, a == b ? start.upperBound : 0)))
    }

    override func mouseUp(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        defer { pressed = nil }
        guard let hit = hit(point) else { return }
        if let pressed {
            if hit.entry.layout.action(at: hit.point) == pressed { perform(pressed, in: hit.entry) }
            return
        }
        let isClick = event.clickCount == 1 && hypot(point.x - pressPoint.x, point.y - pressPoint.y) < 3
        if isClick, let url = hit.entry.layout.link(at: hit.point) { transcript?.handlers.link(url) }
        if copiesSelection, !selectedText.isEmpty { copy(nil) }
    }

    var copiesSelection = false

    func perform(_ action: RowAction, in entry: RowStack.Entry) {
        if let code = entry.layout.codes[action.id] { return Clipboard.copy(code) }
        transcript?.handlers.action(action.id)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .cursorUpdate, .activeInKeyWindow, .inVisibleRect], owner: self))
    }

    override func mouseMoved(with event: NSEvent) { updateCursor(event) }
    override func cursorUpdate(with event: NSEvent) { updateCursor(event) }

    private func updateCursor(_ event: NSEvent) {
        guard let hit = hit(event) else { return NSCursor.arrow.set() }
        if hit.entry.layout.action(at: hit.point) != nil || hit.entry.layout.link(at: hit.point) != nil {
            NSCursor.pointingHand.set()
        } else if hit.entry.layout.isText(at: hit.point) {
            NSCursor.iBeam.set()
        } else {
            NSCursor.arrow.set()
        }
    }

    // MARK: Copy

    var selectedText: String {
        guard let selection, let rows = selection.rows(of: stack) else { return "" }
        return rows.compactMap { index in
            selection.range(in: index, of: stack).map { (stack.entries[index].layout.text as NSString).substring(with: NSRange(location: $0.lowerBound, length: $0.count)) }
        }.joined(separator: "\n\n")
    }

    @objc func copy(_ sender: Any?) {
        guard let selection, let rows = selection.rows(of: stack), !selectedText.isEmpty else { return }
        let rich = NSMutableAttributedString()
        for index in rows {
            guard let range = selection.range(in: index, of: stack) else { continue }
            if rich.length > 0 { rich.append(NSAttributedString(string: "\n\n")) }
            rich.append(stack.entries[index].layout.rich(range))
        }
        Clipboard.copy(selectedText, rich: rich.rtf(from: NSRange(location: 0, length: rich.length)))
    }

    override func selectAll(_ sender: Any?) {
        guard let first = stack.entries.first, let last = stack.entries.last else { return }
        selection = TextSelection(anchor: .init(row: first.row.id, index: 0), focus: .init(row: last.row.id, index: last.layout.length))
        arrange()
    }

    @objc func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        item.action == #selector(copy(_:)) ? !selectedText.isEmpty : true
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard let hit = hit(event) else { return nil }
        let menu = NSMenu()
        if !selectedText.isEmpty { menu.addItem(withTitle: "Copy", action: #selector(copy(_:)), keyEquivalent: "") }
        if let url = hit.entry.layout.link(at: hit.point) {
            menu.addItem(BlockItem("Open Link") { [weak self] in self?.transcript?.handlers.link(url) })
            menu.addItem(BlockItem("Copy Link") { Clipboard.copy(url.absoluteString) })
        }
        if let action = hit.entry.layout.action(at: hit.point) {
            for item in transcript?.handlers.menu(action.id) ?? [] { menu.addItem(BlockItem(item.title, item.run)) }
        }
        if let table = hit.entry.layout.tables.first(where: { $0.rect.contains(hit.point) }) { menu.addItem(BlockItem("Copy Table") { Clipboard.copy(table.text, table: true) }) }
        if let message = hit.entry.row.message, message.hasText { menu.addItem(BlockItem("Copy Message") { Clipboard.copy(message.content) }) }
        return menu.items.isEmpty ? nil : menu
    }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53, selection != nil {
            selection = nil
            arrange()
            return
        }
        super.keyDown(with: event)
    }

    // MARK: VoiceOver

    override func isAccessibilityElement() -> Bool { true }

    override func accessibilityChildren() -> [Any]? {
        stack.entries.map { entry in
            let element = elements[entry.row.id] ?? RowElement(row: entry.row.id, document: self)
            elements[entry.row.id] = element
            return element
        }
    }

    func views(in entry: RowStack.Entry) -> [NSView] { entry.layout.slots.compactMap { slotViews[$0.id] } }

    func screenRect(_ rect: CGRect, in entry: RowStack.Entry) -> CGRect {
        guard let window else { return .zero }
        return window.convertToScreen(convert(rect.offsetBy(dx: columnX, dy: entry.top), to: nil))
    }
}

/// A menu item that runs a closure.
@MainActor
final class BlockItem: NSMenuItem {
    private let run: () -> Void

    init(_ title: String, _ run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(perform(_:)), keyEquivalent: "")
        target = self
    }

    required init(coder: NSCoder) { fatalError("Menu items are made in code.") }
    @objc private func perform(_ sender: Any?) { run() }
}
