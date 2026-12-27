import AppKit
import PrismUI
import SwiftUI

/// The text field of the composer. It is AppKit's own text view, so editing works as in every Mac app.
struct ComposerTextView: NSViewRepresentable {
    let model: ComposerModel
    let theme: Theme
    let size: CGFloat
    let sendKey: SendKey
    let placeholder: String
    @Binding var height: CGFloat
    let send: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(model: model) }

    func makeNSView(context: Context) -> NSScrollView {
        let text = MessageTextView(usingTextLayoutManager: true)
        text.delegate = context.coordinator
        text.model = model
        text.isRichText = false
        text.drawsBackground = false
        text.allowsUndo = true
        text.isAutomaticQuoteSubstitutionEnabled = false
        text.isAutomaticDashSubstitutionEnabled = false
        text.isContinuousSpellCheckingEnabled = true
        text.textContainerInset = NSSize(width: 0, height: 1)
        text.textContainer?.lineFragmentPadding = 0
        text.textContainer?.widthTracksTextView = true
        text.isVerticallyResizable = true
        text.autoresizingMask = .width
        text.setAccessibilityLabel("Message")
        text.setAccessibilityIdentifier("composer")
        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .overlay
        scroll.autohidesScrollers = true
        scroll.documentView = text
        model.focus = { [weak text] in _ = text?.window?.makeFirstResponder(text) }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let text = scroll.documentView as? MessageTextView else { return }
        text.send = send
        text.sendKey = sendKey
        text.placeholder = placeholder
        text.placeholderColor = theme.faint.nsColor
        let font = NSFont.systemFont(ofSize: size)
        if text.font != font { text.font = font }
        if text.textColor != theme.body.nsColor { text.textColor = theme.body.nsColor }
        text.insertionPointColor = theme.accent.nsColor
        if text.string != model.text {
            text.string = model.text
            text.setSelectedRange(NSRange(location: (model.text as NSString).length, length: 0))
            text.undoManager?.removeAllActions()
            text.needsDisplay = true
        }
        context.coordinator.height = $height
        if ControlRegistry.shared.isOn {
            ControlRegistry.shared.set(.init(id: "composer", label: placeholder, value: model.text, fill: { [model] in model.text = $0 }), for: text)
        }
        DispatchQueue.main.async { context.coordinator.measure(text) }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        let model: ComposerModel
        var height: Binding<CGFloat>?

        init(model: ComposerModel) { self.model = model }

        func textDidChange(_ notification: Notification) {
            guard let text = notification.object as? MessageTextView else { return }
            model.text = text.string
            text.needsDisplay = true
            measure(text)
        }

        func measure(_ text: NSTextView) {
            guard let layout = text.textLayoutManager else { return }
            layout.ensureLayout(for: layout.documentRange)
            let next = ceil(max(layout.usageBoundsForTextContainer.height, (text.font?.boundingRectForFont.height ?? 16) * 0.9)) + 2
            if let height, height.wrappedValue != next { height.wrappedValue = next }
        }
    }
}

final class MessageTextView: NSTextView {
    weak var model: ComposerModel?
    var send: () -> Void = {}
    var sendKey = SendKey.return
    var placeholder = ""
    var placeholderColor = NSColor.placeholderTextColor

    override func keyDown(with event: NSEvent) {
        guard let model, !hasMarkedText() else { return super.keyDown(with: event) }
        let isListed = !model.commands.isEmpty
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        switch (event.keyCode, flags) {
        case (125, []) where isListed: model.moveSelection(1)
        case (126, []) where isListed: model.moveSelection(-1)
        case (48, []) where isListed: model.complete()
        case (36, []) where isListed:
            // A name that is typed in full runs at once.
            if model.commands[model.selected].name == model.text { send() } else { model.complete() }
        case (53, []) where isListed: model.closeList()
        case (36, []) where sendKey == .return, (76, []) where sendKey == .return, (36, .command), (76, .command): send()
        case (36, .option), (36, .shift): insertNewlineIgnoringFieldEditor(nil)
        default: super.keyDown(with: event)
        }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.keyCode == 36, event.modifierFlags.contains(.command), window?.firstResponder === self {
            send()
            return true
        }
        return super.performKeyEquivalent(with: event)
    }

    override func paste(_ sender: Any?) {
        if model?.paste(from: .general) != true { pasteAsPlainText(sender) }
    }

    override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        if item.action == #selector(paste(_:)), NSPasteboard.general.canReadObject(forClasses: [NSImage.self, NSURL.self]) { return true }
        return super.validateUserInterfaceItem(item)
    }

    /// Files dropped on the text become attachments. The composer's own drop area takes them.
    override var acceptableDragTypes: [NSPasteboard.PasteboardType] { super.acceptableDragTypes.filter { $0 == .string } }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard string.isEmpty, !hasMarkedText() else { return }
        (placeholder as NSString).draw(at: NSPoint(x: 0, y: textContainerInset.height), withAttributes: [.font: font ?? .systemFont(ofSize: 14), .foregroundColor: placeholderColor])
    }
}
