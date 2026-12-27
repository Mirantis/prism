import AppKit
import PrismText
import PrismUI

/// AppKit asks for accessibility values on the main thread, through methods that Swift sees as nonisolated.
private func onMain<Element, T>(_ element: Element, _ body: @MainActor (Element) -> T) -> T {
    let element = Boxed(value: element)
    let box: Boxed<T> = MainActor.assumeIsolated { Boxed(value: body(element.value)) }
    return box.value
}

private struct Boxed<T>: @unchecked Sendable { let value: T }

/// A message as VoiceOver sees it: who wrote it, its text, and its links and buttons.
@MainActor
final class RowElement: NSAccessibilityElement {
    private let row: String
    private weak var document: TranscriptDocument?

    init(row: String, document: TranscriptDocument) {
        self.row = row
        self.document = document
        super.init()
        setAccessibilityParent(document)
        setAccessibilityRole(.group)
        setAccessibilityIdentifier("message:" + row)
    }

    private var entry: RowStack.Entry? { document?.stack.entry(row) }

    override func accessibilityLabel() -> String? { onMain(self) { $0.label } }
    override func accessibilityFrame() -> NSRect { onMain(self) { $0.frame } }
    override func accessibilityChildren() -> [Any]? { onMain(self) { $0.parts } }

    private var label: String? {
        guard let row = entry?.row else { return nil }
        if case .day(let day) = row.kind { return day }
        return [row.speaker, row.time].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    private var frame: NSRect {
        guard let entry, let document else { return .zero }
        return document.screenRect(CGRect(x: 0, y: 0, width: entry.layout.width, height: entry.layout.height), in: entry)
    }

    private var parts: [Any]? {
        guard let entry, let document else { return nil }
        let bounds = CGRect(x: 0, y: 0, width: entry.layout.width, height: entry.layout.height)
        var children: [Any] = []
        if entry.layout.length > 0 { children.append(part(.staticText, entry.layout.text, document.screenRect(bounds, in: entry))) }
        if let failure = entry.row.failure { children.append(part(.staticText, "Not sent: " + failure, document.screenRect(bounds, in: entry))) }
        for link in entry.layout.links {
            let title = (entry.layout.text as NSString).substring(with: NSRange(location: link.range.lowerBound, length: link.range.count))
            let rect = entry.layout.rects(for: link.range).first ?? bounds
            children.append(part(.link, title, document.screenRect(rect, in: entry)) { document.transcript?.handlers.link(link.url) })
        }
        for action in entry.layout.actions {
            children.append(part(.button, action.label, document.screenRect(action.rect, in: entry)) { document.perform(action, in: entry) })
        }
        for table in entry.layout.tables { children.append(part(.button, "Copy Table", document.screenRect(table.rect, in: entry)) { Clipboard.copy(table.text, table: true) }) }
        return children + document.views(in: entry)
    }

    private func part(_ role: NSAccessibility.Role, _ text: String, _ frame: NSRect, press: (() -> Void)? = nil) -> PartElement {
        let part = PartElement(press: press)
        part.setAccessibilityParent(self)
        part.setAccessibilityRole(role)
        if role == .staticText { part.setAccessibilityValue(text) } else { part.setAccessibilityLabel(text) }
        part.setAccessibilityFrame(frame)
        return part
    }
}

@MainActor
private final class PartElement: NSAccessibilityElement {
    private let press: (() -> Void)?

    init(press: (() -> Void)?) {
        self.press = press
        super.init()
    }

    override func accessibilityPerformPress() -> Bool {
        onMain(self) {
            $0.press?()
            return $0.press != nil
        }
    }
}
