import AppKit
import PrismChat
import PrismRuntime
import PrismText
import PrismTranscript
import PrismUI

/// A chart, a table or a form of the agent in a window of its own. It stays current with its message, and its buttons work.
@MainActor
final class GeneratedUIWindowController: NSWindowController, NSWindowDelegate {
    let transcript = TranscriptView()
    let message: String
    private let app: AppModel
    private let conversation: Conversation
    private var slots: SlotFactory!
    private var trackers: [Tracker] = []

    init(app: AppModel, conversation: Conversation, message: String) {
        (self.app, self.conversation, self.message) = (app, conversation, message)
        let window = PrismWindow(contentRect: NSRect(x: 0, y: 0, width: 620, height: 420),
                                 styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: true)
        super.init(window: window)
        window.isInBackground = app.options.isBackground
        window.isReleasedWhenClosed = false
        window.titlebarAppearsTransparent = true
        window.contentMinSize = NSSize(width: 360, height: 160)
        window.delegate = self
        slots = SlotFactory(app: app, window: WindowModel(app: app, thread: conversation.id, isQuickAsk: true), transcript: transcript)
        transcript.opensAtTop = true
        transcript.handlers.makeSlot = { [weak self] in self?.slots.view(for: $0) }
        transcript.handlers.link = { [app, weak window] in LinkOpener.open($0, settings: app.settings, window: window) }
        window.contentView = transcript
        trackers = [
            Tracker { [weak self] in
                guard let self else { return }
                window.appearance = NSAppearance(named: app.theme.isLight ? .aqua : .darkAqua)
                window.backgroundColor = app.theme.background.nsColor
                transcript.theme = app.theme
                transcript.style = app.textStyle
                transcript.maximumWidth = 880
            },
            Tracker { [weak self] in self?.update() },
        ]
    }

    required init?(coder: NSCoder) { nil }

    func show() {
        guard let window = window as? PrismWindow else { return }
        window.setContentSize(NSSize(width: 620, height: min(max(transcript.contentHeight, 160), 760)))
        if !app.options.isBackground { window.center() }
        window.present()
    }

    private func update() {
        guard var row = app.chat.rows(of: conversation).first(where: { $0.id == message }) else { return }
        row.isAlone = true
        window?.title = row.message?.generatedUI?.title ?? "Prism"
        transcript.show([row], animated: false)
    }

    func windowWillClose(_ notification: Notification) { app.closed(self) }
}
