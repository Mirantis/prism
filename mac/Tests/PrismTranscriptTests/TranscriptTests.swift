import AppKit
import PrismRuntime
import PrismText
import PrismUI
import Testing

@testable import PrismTranscript

/// The transcript in a window that never shows.
@MainActor
@Suite struct TranscriptTests {
    let view = TranscriptView()
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 600), styleMask: .borderless, backing: .buffered, defer: true)
    var document: TranscriptDocument { view.document }

    init() {
        window.isReleasedWhenClosed = false
        window.contentView = view
        view.layoutSubtreeIfNeeded()
        Clipboard.board = NSPasteboard(name: .init("prism-tests"))
    }

    private func reply(_ id: String, _ text: String) -> TranscriptRow {
        TranscriptRow(id: id, kind: .message(Message(id: id, threadId: "t", role: .agent, content: text), .stored), time: "09:41")
    }

    private func own(_ id: String, _ text: String, _ delivery: TranscriptRow.Delivery = .stored) -> TranscriptRow {
        TranscriptRow(id: id, kind: .message(Message(id: id, threadId: "t", role: .user, content: text), delivery), side: .own, time: "09:41")
    }

    private func paragraphs(_ count: Int) -> String { (0..<count).map { "Paragraph \($0) of a long reply." }.joined(separator: "\n\n") }

    /// Where a piece of text is in the window.
    private func point(_ text: String, in row: String, end: Bool = false) throws -> NSPoint {
        let entry = try #require(document.stack.entry(row))
        let range = (entry.layout.text as NSString).range(of: text)
        let rect = try #require(entry.layout.rects(for: range.location..<range.location + range.length).first)
        let x = (view.bounds.width - document.columnWidth) / 2 + (end ? rect.maxX - 1 : rect.minX + 1)
        return document.convert(NSPoint(x: x, y: entry.top + rect.midY), to: nil)
    }

    private func event(_ type: NSEvent.EventType, _ point: NSPoint, clicks: Int = 1, _ flags: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.mouseEvent(with: type, location: point, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: clicks, pressure: 1)!
    }

    private func click(_ point: NSPoint, clicks: Int = 1, _ flags: NSEvent.ModifierFlags = []) {
        document.mouseDown(with: event(.leftMouseDown, point, clicks: clicks, flags))
        document.mouseUp(with: event(.leftMouseUp, point, clicks: clicks, flags))
    }

    @Test func aDragSelectsAcrossMessagesAndCopies() throws {
        view.show([own("a", "Is the build green?"), reply("b", "Yes. **All 412 tests** passed.")])
        document.mouseDown(with: event(.leftMouseDown, try point("build", in: "a")))
        document.mouseDragged(with: event(.leftMouseDragged, try point("tests", in: "b", end: true)))
        document.mouseUp(with: event(.leftMouseUp, try point("tests", in: "b", end: true)))
        #expect(view.selectedText.hasPrefix("build green?"))
        #expect(view.selectedText.hasSuffix("All 412 tests"))
        document.copy(nil)
        #expect(Clipboard.board.string(forType: .string) == view.selectedText)
        #expect(Clipboard.board.data(forType: .rtf) != nil)
    }

    @Test func clicksSelectWordsAndParagraphs() throws {
        view.show([reply("a", "One two three.\n\nFour five six.")])
        click(try point("two", in: "a"), clicks: 2)
        #expect(view.selectedText == "two")
        click(try point("five", in: "a"), clicks: 3)
        #expect(view.selectedText.trimmingCharacters(in: .newlines) == "Four five six.")
        click(try point("One", in: "a"))
        #expect(view.selectedText.isEmpty)
        click(try point("three", in: "a", end: true), .shift)
        #expect(view.selectedText.hasPrefix("One two thre"))
    }

    @Test func theSelectionStaysOnItsTextWhenOlderMessagesLoad() throws {
        let first = reply("b", "Keep this selected.")
        view.show([first])
        click(try point("this", in: "b"), clicks: 2)
        view.show([own("a", "Older"), first])
        #expect(view.selectedText == "this")
    }

    @Test func selectAllTakesEveryMessage() {
        view.show([own("a", "First"), reply("b", "Second")])
        document.selectAll(nil)
        #expect(view.selectedText.contains("First") && view.selectedText.contains("Second"))
    }

    @Test func aReaderAtTheEndFollowsNewMessages() {
        let rows = (0..<30).map { reply("m\($0)", "Message \($0)") }
        view.show(rows)
        #expect(view.isAtEnd)
        view.show(rows + [reply("new", "Short")])
        #expect(view.isAtEnd)
        #expect(abs(view.visibleBottom - document.frame.maxY) < 1)
    }

    @Test func aLongReplyShowsFromItsFirstLine() throws {
        let rows = (0..<30).map { reply("m\($0)", "Message \($0)") }
        view.show(rows)
        view.show(rows + [reply("long", paragraphs(60))])
        let top = try #require(document.stack.entry("long")).top
        #expect(abs(view.visibleTop - top) < 20)
        #expect(!view.isAtEnd)
    }

    @Test func aReaderFurtherUpKeepsTheirPlace() throws {
        let rows = (10..<60).map { reply("m\($0)", "Message \($0)") }
        view.show(rows)
        view.reveal(row: "m30", animated: false)
        let place = try #require(view.readingPosition)
        view.show(rows + [reply("new", "Later")])
        #expect(view.readingPosition == place)
        view.show((0..<10).map { reply("m\($0)", "Message \($0)") } + rows)
        #expect(view.readingPosition == place)
        window.setContentSize(NSSize(width: 500, height: 600))
        #expect(view.readingPosition?.row == place.row)
    }

    @Test func findsTextInEveryMessage() {
        view.show((0..<40).map { reply("m\($0)", $0 % 10 == 0 ? "Résumé \($0)" : "Other") })
        #expect(view.find("resume") == 4)
        #expect(view.currentMatch == 4)
        view.findNext(1)
        #expect(view.currentMatch == 1)
        #expect(view.visibleTop < 200)
        #expect(view.find("absent") == 0)
        #expect(view.find("") == 0)
    }

    @Test func findGoesOnWhenRowsWithMatchesGoAway() {
        let rows = (0..<5).map { reply("m\($0)", "Same words") }
        view.show(rows)
        #expect(view.find("same") == 5)
        view.show(Array(rows.prefix(3)))
        #expect(view.matchCount == 3 && view.currentMatch == 3)
        view.findNext(-1)
        #expect(view.currentMatch == 2)
        view.show([reply("other", "Nothing")])
        view.findNext(1)
        #expect(view.matchCount == 0 && view.currentMatch == 0)
    }

    @Test func aCopyOfSeveralParagraphsHasRichText() throws {
        view.show([reply("a", "One **bold**.\n\nTwo.")])
        document.selectAll(nil)
        document.copy(nil)
        let data = try #require(Clipboard.board.data(forType: .rtf))
        let text = try NSAttributedString(data: data, options: [.documentType: NSAttributedString.DocumentType.rtf], documentAttributes: nil)
        #expect(text.string.contains("One bold.") && text.string.contains("Two."))
    }

    @Test func aFailedMessageOffersRetryAndEdit() throws {
        var pressed: [String] = []
        view.handlers.action = { pressed.append($0) }
        view.show([own("a", "Hello", .failed("Office hours only"))])
        let entry = try #require(document.stack.entry("a"))
        for id in ["retry:a", "edit:a"] {
            let rect = try #require(entry.layout.actions.first { $0.id == id }).rect
            let x = (view.bounds.width - document.columnWidth) / 2 + rect.midX
            click(document.convert(NSPoint(x: x, y: entry.top + rect.midY), to: nil))
        }
        #expect(pressed == ["retry:a", "edit:a"])
    }

    @Test func voiceOverReadsMessagesAndPressesTheirButtons() throws {
        var opened: [URL] = []
        view.handlers.link = { opened.append($0) }
        view.show([own("a", "Hello"), reply("b", "See [the report](https://example.com/report).\n\n```sh\nls\n```")])
        let rows = try #require(document.accessibilityChildren() as? [NSAccessibilityElement])
        #expect(rows.map { $0.accessibilityLabel() } == ["You, 09:41", "Agent, 09:41"])
        let parts = try #require(rows[1].accessibilityChildren() as? [NSAccessibilityElement])
        #expect((parts[0].accessibilityValue() as? String)?.contains("See the report") == true)
        let link = try #require(parts.first { $0.accessibilityRole() == .link })
        #expect(link.accessibilityPerformPress())
        #expect(opened == [URL(string: "https://example.com/report")!])
        let copy = try #require(parts.first { $0.accessibilityLabel() == "Copy code" })
        #expect(copy.accessibilityPerformPress())
        #expect(Clipboard.board.string(forType: .string) == "ls")
    }

    @Test func aVeryTallMessageKeepsFewStrips() {
        view.show([reply("a", paragraphs(4000))])
        view.scrollToEnd(animated: false)
        for y in stride(from: 0.0, to: document.frame.height, by: 5000) { view.contentView.setBoundsOrigin(NSPoint(x: 0, y: y)) }
        #expect(document.subviews.count < 12)
    }

    @Test func slotsTakeTheirMeasuredHeight() throws {
        final class Box: NSView, SlotView {
            let isReusable = false
            func show(_ content: SlotContent) -> Bool { true }
        }
        view.handlers.makeSlot = { _ in Box() }
        view.show([TranscriptRow(id: "working", kind: .working(queued: false)), reply("b", "After")])
        let before = try #require(document.stack.entry("b")).top
        view.measured("working", height: 122)
        #expect(try #require(document.stack.entry("b")).top == before + 100)
        #expect(document.subviews.contains { $0 is Box && $0.frame.height == 122 })
    }
}
