import AppKit
import PrismUI
import SwiftUI

/// A small panel over any app: type, send, and read the reply there.
@MainActor
final class QuickAskController: NSWindowController, NSWindowDelegate {
    private let app: AppModel
    let model: WindowModel
    let chat: ChatViewController
    private var trackers: [Tracker] = []
    private var sheet: PanelSheet?
    private var isAsking = false

    init(app: AppModel) {
        self.app = app
        model = WindowModel(app: app, thread: nil, isQuickAsk: true)
        chat = ChatViewController(app: app, window: model)
        let panel = QuickAskPanel(contentRect: NSRect(x: 0, y: 0, width: 640, height: 150), styleMask: [.titled, .fullSizeContentView, .nonactivatingPanel], backing: .buffered, defer: true)
        super.init(window: panel)
        panel.isInBackground = app.options.isBackground
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.isMovableByWindowBackground = true
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.animationBehavior = .utilityWindow
        panel.title = "Quick Ask"
        panel.delegate = self
        panel.contentViewController = chat
        chat.composerChanged = { [weak self] in self?.place() }
        trackers = [
            Tracker { [weak self] in
                panel.appearance = NSAppearance(named: app.theme.isLight ? .aqua : .darkAqua)
                panel.backgroundColor = app.theme.background.nsColor
                self?.place()
            },
            Tracker { [weak self] in
                _ = self?.model.thread
                _ = self?.model.composer.commands.count
                self?.place()
            },
        ]
        sheet = PanelSheet(app: app, model: model, window: panel)
    }

    required init?(coder: NSCoder) { nil }

    var openSheet: NSWindow? { sheet?.sheet }

    func toggle() { window?.isVisible == true ? close() : show() }

    func show() {
        guard let panel = window as? QuickAskPanel else { return }
        place()
        panel.present()
        chat.focusComposer()
    }

    override func close() {
        if model.composer.isUnsaved { model.composer.saveNow() }
        model.panel = nil
        window?.orderOut(nil)
        // Nothing would show that the microphone is still on.
        app.voice.leave(model.composer)
        app.voice.endCall(in: model.thread)
        // The next question starts a conversation of its own.
        if model.conversation?.turn == .idle { model.open(thread: nil) }
    }

    func windowDidResignKey(_ notification: Notification) {
        if app.settings[Settings.quickAskClosesOnBlur], !isAsking, window?.attachedSheet == nil, !app.voice.isUsed(by: model) { close() }
    }

    /// Moves the conversation into a window.
    func openInWindow() {
        guard let thread = model.thread else { return }
        app.openWindow(thread: thread)
        window?.orderOut(nil)
        model.open(thread: nil)
    }

    /// The person marks a part of the screen, and the picture goes with the message.
    func attachScreenshot() {
        guard !app.options.isBackground else { return }
        isAsking = true
        window?.orderOut(nil)
        let file = FileManager.default.temporaryDirectory.appending(path: "Screenshot \(UUID().uuidString.prefix(8)).png")
        let process = Process()
        process.executableURL = URL(filePath: "/usr/sbin/screencapture")
        process.arguments = ["-i", "-x", file.path(percentEncoded: false)]
        process.terminationHandler = { [weak self] _ in Task { @MainActor in self?.screenshotTaken(file) } }
        do { try process.run() } catch {
            isAsking = false
            show()
        }
    }

    private func screenshotTaken(_ file: URL) {
        if let data = try? Data(contentsOf: file) { model.composer.add(data, name: "Screenshot.png", type: .png) }
        try? FileManager.default.removeItem(at: file)
        isAsking = false
        show()
    }

    // MARK: Place

    private func place() {
        guard let window else { return }
        let settings = app.settings
        // An empty panel is as high as what the person writes, with the commands over it.
        let commands = model.composer.commands.count
        let empty = 48 + chat.composerHeight + (commands > 0 ? min(CGFloat(commands) * 31 + 19, 238) : 0)
        let height = model.thread == nil ? empty : max(empty, settings[Settings.quickAskHeight])
        let size = NSSize(width: settings[Settings.quickAskWidth], height: height)
        guard !app.options.isBackground, let area = screen?.visibleFrame else { return window.setContentSize(size) }
        let top = area.maxY - area.height * 0.2
        let origin: NSPoint = switch settings[Settings.quickAskPosition] {
        case .center: NSPoint(x: area.midX - size.width / 2, y: max(area.minY, top - size.height))
        case .top: NSPoint(x: area.midX - size.width / 2, y: area.maxY - size.height)
        case .bottom: NSPoint(x: area.midX - size.width / 2, y: area.minY)
        case .left: NSPoint(x: area.minX, y: area.midY - size.height / 2)
        case .right: NSPoint(x: area.maxX - size.width, y: area.midY - size.height / 2)
        }
        window.setFrame(NSRect(origin: origin, size: size), display: true, animate: window.isVisible && settings[Settings.animation] != .off)
    }

    private var screen: NSScreen? {
        switch app.settings[Settings.quickAskDisplay] {
        case .pointer: NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) } ?? NSScreen.main
        case .activeWindow: NSScreen.main
        case .menuBar: NSScreen.screens.first
        }
    }
}

/// Takes the keyboard while the app behind keeps its place in front.
final class QuickAskPanel: NSPanel {
    var isInBackground = false

    override var canBecomeKey: Bool { true }
    override var isKeyWindow: Bool { isInBackground ? isVisible : super.isKeyWindow }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { isInBackground ? frameRect : super.constrainFrameRect(frameRect, to: screen) }
    override func cancelOperation(_ sender: Any?) { windowController?.close() }

    func present() {
        guard isInBackground else { return makeKeyAndOrderFront(nil) }
        setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        orderFrontRegardless()
    }
}
