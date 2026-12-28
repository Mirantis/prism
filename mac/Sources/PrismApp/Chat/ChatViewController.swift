import AppKit
import PrismChat
import PrismRuntime
import PrismText
import PrismTranscript
import PrismUI
import SwiftUI

/// The conversation of a window: the transcript, with the composer and the find bar over it.
@MainActor
final class ChatViewController: NSViewController {
    let app: AppModel
    let window: WindowModel
    let transcript = TranscriptView()
    private let composerBar: NSHostingView<AnyView>
    private let topBar: NSHostingView<AnyView>
    private let welcome: NSHostingView<AnyView>
    private let topShade = ShadeView(isAtTop: true)
    private let bottomShade = ShadeView(isAtTop: false)
    private let state = ChatViewState()
    private var slots: SlotFactory!
    private var trackers: [Tracker] = []
    private var shown: String?
    /// Where the reading position of `shown` is kept.
    private var store: LocalStore
    private var preview: FilePreview?
    private(set) var composerHeight: CGFloat = 90
    /// Tells the panel that the composer has another height.
    var composerChanged: () -> Void = {}
    private var barHeight: CGFloat = 0

    init(app: AppModel, window: WindowModel) {
        self.app = app
        self.window = window
        store = app.store
        composerBar = NSHostingView(rootView: AnyView(EmptyView()))
        topBar = NSHostingView(rootView: AnyView(EmptyView()))
        welcome = NSHostingView(rootView: AnyView(EmptyView()))
        super.init(nibName: nil, bundle: nil)
        slots = SlotFactory(app: app, window: window, transcript: transcript)
        composerBar.rootView = AnyView(Themed(app: app) { [state, weak self] in
            ComposerView(app: app, window: window, model: window.composer, state: state) { self?.composerResized($0) } toEnd: { self?.scrollToEnd() } attach: { self?.chooseFiles() }
        })
        topBar.rootView = AnyView(Themed(app: app) { [state, weak self] in
            ChatTopBar(app: app, window: window, state: state) { self?.findNext($0) } resized: { self?.barResized($0) }
        })
        welcome.rootView = AnyView(Themed(app: app) {
            if app.needsRuntime { SetupView(app: app, installer: app.installer) } else if !window.isQuickAsk { WelcomeView(app: app, window: window) }
        })
        for view in [composerBar, topBar, welcome] {
            view.sizingOptions = []
            if window.isQuickAsk { view.safeAreaRegions = [] }
        }
    }

    required init?(coder: NSCoder) { nil }

    override func loadView() {
        view = FlippedView()
        for part in [transcript, topShade, bottomShade, topBar, composerBar] { view.addSubview(part) }
        transcript.handlers = handlers()
        trackers = [
            Tracker { [weak self] in self?.updateLook() },
            Tracker { [weak self] in self?.updateRows() },
            Tracker { [weak self] in self?.updateFind() },
            Tracker { [weak self] in self?.showTarget() },
        ]
    }

    private func handlers() -> TranscriptView.Handlers {
        var handlers = TranscriptView.Handlers()
        handlers.action = { [weak self] in self?.perform($0) }
        handlers.link = { [weak self] url in
            guard let self else { return }
            if let link = AppLink(url) { return app.open(link) }
            LinkOpener.open(url, settings: app.settings, window: view.window)
        }
        handlers.nearTop = { [weak self] in
            guard let self, let conversation = window.conversation, conversation.hasOlder, !conversation.isLoadingOlder else { return }
            Task { await self.app.chat.loadOlder(conversation) }
        }
        handlers.following = { [state] in state.isAtEnd = $0 }
        handlers.drag = { [weak self] action in
            guard let self, let file = file(action) else { return nil }
            return FilePromise.provider(file, client: app.chat.client)
        }
        handlers.menu = { [weak self] action in
            guard let self, let file = file(action) else { return [] }
            return [("Open", { self.open(file) }), ("Save As…", { self.save(file) })]
        }
        handlers.makeSlot = { [weak self] in self?.slots.view(for: $0) }
        return handlers
    }

    // MARK: Layout

    override func viewDidLayout() {
        super.viewDidLayout()
        let bounds = view.bounds
        // The panel's own bar is in the place of a title bar.
        let top = window.isQuickAsk ? 0 : view.safeAreaInsets.top
        transcript.frame = bounds
        transcript.cover = (top + barHeight + 8, composerHeight + 8)
        welcome.frame = NSRect(x: 0, y: top, width: bounds.width, height: max(0, bounds.height - top - composerHeight))
        topBar.frame = NSRect(x: 0, y: top, width: bounds.width, height: max(barHeight, 1))
        composerBar.frame = NSRect(x: 0, y: bounds.height - composerHeight - 260, width: bounds.width, height: composerHeight + 260)
        topShade.frame = NSRect(x: 0, y: 0, width: bounds.width - 14, height: top + (window.isQuickAsk ? barHeight : 0) + 10)
        bottomShade.frame = NSRect(x: 0, y: bounds.height - composerHeight - 24, width: bounds.width - 14, height: composerHeight + 24)
    }

    private func composerResized(_ height: CGFloat) {
        guard height != composerHeight else { return }
        composerHeight = height
        view.needsLayout = true
        view.layoutSubtreeIfNeeded()
        composerChanged()
    }

    private func barResized(_ height: CGFloat) {
        guard height != barHeight else { return }
        barHeight = height
        view.needsLayout = true
    }

    // MARK: Updates

    private func updateLook() {
        transcript.theme = app.theme
        transcript.style = app.textStyle
        transcript.maximumWidth = app.settings[Settings.conversationWidth].points
        transcript.copiesSelection = app.settings[Settings.copyOnSelect]
        for shade in [topShade, bottomShade] { shade.color = app.settings[Settings.windowTransparency] > 0 ? nil : app.theme.background }
    }

    private func updateRows() {
        let conversation = window.conversation
        let rows = conversation.map { app.chat.rows(of: $0) } ?? []
        // At launch the last conversation is on its way.
        let isEmpty = rows.isEmpty && (conversation?.isLoaded ?? app.hasReopened)
        if isEmpty, welcome.superview == nil { view.addSubview(welcome, positioned: .above, relativeTo: transcript) }
        welcome.isHidden = !isEmpty
        composerBar.isHidden = isEmpty && app.needsRuntime
        transcript.isHidden = isEmpty
        let isOther = conversation?.id != shown
        if isOther {
            savePosition()
            shown = conversation?.id
            store = app.store
            transcript.show([])
        }
        transcript.show(rows, animated: !isOther && app.settings[Settings.animation] != .off)
        if window.isFinding { state.matches = (transcript.currentMatch, transcript.matchCount) }
        if isOther, let conversation { restorePosition(conversation) }
    }

    /// Where the person reads. `nil` as the value means the newest message.
    var position: (key: String, value: TranscriptView.ReadingPosition?)? {
        guard let shown, !transcript.rows.isEmpty else { return nil }
        return (shown, transcript.isAtEnd ? nil : storedPosition)
    }

    /// The place of the reader by a message that the runtime has. A note, a day or an unsent message is not there after a relaunch.
    private var storedPosition: TranscriptView.ReadingPosition? {
        let rows = transcript.rows
        guard let place = transcript.readingPosition, let index = rows.firstIndex(where: { $0.id == place.row }) else { return nil }
        func isStored(_ row: TranscriptRow) -> Bool { if case .message(_, .stored) = row.kind { true } else { false } }
        if isStored(rows[index]) { return place }
        guard let near = rows[index...].first(where: isStored) ?? rows[..<index].last(where: isStored) else { return nil }
        return TranscriptView.ReadingPosition(row: near.id, offset: 0)
    }

    func savePosition() {
        guard let position else { return }
        Task { [store] in await store.set(position.value, position.key, in: .position) }
    }

    private func restorePosition(_ conversation: Conversation) {
        Task { [store] in
            guard let position = await store.get(TranscriptView.ReadingPosition.self, conversation.id, in: .position), shown == conversation.id, transcript.isAtEnd else { return }
            if transcript.restore(position) { return }
            // The message is on an older page.
            for await isDone in Observations({ conversation.isLoaded || conversation.loadError != nil }) where isDone { break }
            await app.chat.load(conversation, until: position.row)
            // The person can have gone elsewhere or scrolled since then.
            guard shown == conversation.id, transcript.isAtEnd else { return }
            updateRows()
            transcript.restore(position)
        }
    }

    private func showTarget() {
        guard let target = window.target, let conversation = window.conversation, conversation.isLoaded else { return }
        Task {
            await app.chat.load(conversation, until: target)
            window.target = nil
            updateRows()
            transcript.reveal(row: target)
        }
    }

    // MARK: Find

    private func updateFind() {
        let text = window.isFinding ? window.findText : ""
        _ = window.thread
        transcript.find(text)
        state.matches = (transcript.currentMatch, transcript.matchCount)
        if window.isFinding, let conversation = window.conversation, conversation.hasOlder, !text.isEmpty { loadAll(conversation, text) }
    }

    /// Find covers the whole conversation, so the older messages load too.
    private func loadAll(_ conversation: Conversation, _ text: String) {
        Task {
            while conversation.hasOlder, window.isFinding, window.findText == text, window.conversation === conversation {
                let count = conversation.messages.count
                await app.chat.loadOlder(conversation)
                if conversation.messages.count == count { break }
            }
            guard window.findText == text else { return }
            updateRows()
            state.matches = (transcript.currentMatch, transcript.matchCount)
        }
    }

    func findNext(_ step: Int) {
        transcript.findNext(step)
        state.matches = (transcript.currentMatch, transcript.matchCount)
    }

    // MARK: Actions

    private func perform(_ action: String) {
        let parts = action.split(separator: ":", maxSplits: 1).map(String.init)
        guard parts.count == 2, let conversation = window.conversation else { return }
        let id = parts[1]
        switch parts[0] {
        case "fold": conversation.toggle(id)
        case "copy-message": conversation.messages.first { $0.id == id }.map { Clipboard.copy($0.content) }
        case "open-ui": app.openUI(of: id, in: conversation)
        case "retry": app.chat.retry(id)
        case "edit": window.edit(id)
        case "file": if let file = file(action) { open(file) }
        default: break
        }
    }

    /// The attachment that a button of a message stands for.
    private func file(_ action: String) -> Attachment? {
        guard action.hasPrefix("file:"), let conversation = window.conversation else { return nil }
        let id = action.dropFirst(5)
        return conversation.messages.lazy.compactMap { $0.attachments?.first { $0.id == id } }.first
            ?? app.chat.outbox.messages.lazy.compactMap { $0.message.attachments?.first { $0.id == id } }.first
    }

    private func save(_ file: Attachment) {
        guard !app.options.isBackground, let host = view.window else { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = file.filename
        panel.beginSheetModal(for: host) { [app, window] in
            guard $0 == .OK, let target = panel.url else { return }
            Task {
                do {
                    let data = try Data(contentsOf: await FileCache.shared.file(file, from: app.chat.client))
                    try data.write(to: target, options: .atomic)
                    try FileCache.quarantine(target)
                } catch { window.composer.error = error.localizedDescription }
            }
        }
    }

    func open(_ file: Attachment) {
        let preview = preview ?? FilePreview(app: app)
        self.preview = preview
        preview.show(file) { [weak self] in self?.window.composer.error = $0 }
    }

    func copyLastReply() {
        if let reply = window.conversation?.messages.last(where: { $0.role == .agent && $0.step != true && $0.hasText }) { Clipboard.copy(reply.content) }
    }

    func scrollToEnd() { transcript.scrollToEnd(animated: app.settings[Settings.animation] != .off) }
    func focusComposer() { window.composer.focus() }
    func runCommand(_ line: String) { window.runCommand(line) }

    func chooseFiles() {
        guard !app.options.isBackground, let host = view.window else { return }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.prompt = "Attach"
        panel.beginSheetModal(for: host) { [window] in if $0 == .OK { window.composer.add(panel.urls) } }
    }
}

/// What the bars over the transcript show about it.
@MainActor
@Observable
final class ChatViewState {
    var isAtEnd = true
    var matches = (current: 0, count: 0)
}

final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

/// Fades the transcript out behind the toolbar or the composer.
final class ShadeView: NSView {
    private let isAtTop: Bool

    init(isAtTop: Bool) {
        self.isAtTop = isAtTop
        super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { nil }

    var color: RGB? { didSet { if oldValue != color { needsDisplay = true } } }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func draw(_ dirtyRect: NSRect) {
        guard let color = color?.nsColor else { return }
        NSGradient(colorsAndLocations: (color, 0), (color, 0.6), (color.withAlphaComponent(0), 1))?.draw(in: bounds, angle: isAtTop ? -90 : 90)
    }
}
