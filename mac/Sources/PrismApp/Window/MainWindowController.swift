import AppKit
import PrismTranscript
import PrismUI
import SwiftUI

/// A window: the sidebar, and a conversation or another page beside it.
@MainActor
final class MainWindowController: NSWindowController, NSWindowDelegate, NSToolbarDelegate, NSToolbarItemValidation {
    let app: AppModel
    let model: WindowModel
    let chat: ChatViewController
    private let split = NSSplitViewController()
    private let sidebar: NSSplitViewItem
    private let inspector: NSSplitViewItem
    private let content = NSViewController()
    private var pageView: NSViewController?
    private var shownPage: WindowModel.Page?
    private var trackers: [Tracker] = []
    private var gestures: WindowGestures?
    private var panel: PanelSheet?

    init(app: AppModel, thread: String?) {
        self.app = app
        model = WindowModel(app: app, thread: thread)
        chat = ChatViewController(app: app, window: model)
        // The split view gives each part its size, so SwiftUI measures nothing at launch.
        let list = NSHostingController(rootView: Themed(app: app) { [model] in SidebarView(app: app, window: model) })
        list.sizingOptions = []
        sidebar = NSSplitViewItem(sidebarWithViewController: list)
        inspector = NSSplitViewItem(inspectorWithViewController: NSViewController())
        inspector.viewController.view = NSView()
        let window = PrismWindow(contentRect: NSRect(x: 0, y: 0, width: 1080, height: 760),
                                 styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: true)
        window.isInBackground = app.options.isBackground
        super.init(window: window)
        content.view = NSView()
        sidebar.minimumThickness = 200
        sidebar.maximumThickness = 380
        sidebar.canCollapse = true
        split.addSplitViewItem(sidebar)
        let main = NSSplitViewItem(viewController: content)
        main.minimumThickness = 420
        split.addSplitViewItem(main)
        inspector.minimumThickness = 320
        inspector.maximumThickness = 900
        inspector.canCollapse = true
        inspector.isCollapsed = true
        split.addSplitViewItem(inspector)
        split.splitView.autosaveName = app.options.isBackground ? nil : "main-split"
        // The window takes the size of the view, so it lays out once.
        split.view.frame = NSRect(x: 0, y: 0, width: 1080, height: 760)
        window.contentViewController = split
        window.contentMinSize = NSSize(width: 460, height: 360)
        window.tabbingIdentifier = "conversation"
        window.isReleasedWhenClosed = false
        window.delegate = self
        let toolbar = NSToolbar(identifier: "main")
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        window.toolbar = toolbar
        window.toolbarStyle = .unified
        window.titlebarAppearsTransparent = true
        if !app.options.isBackground {
            window.center()
            windowFrameAutosaveName = app.windows.isEmpty ? "main" : ""
            if let last = app.windows.last?.window { window.setFrameTopLeftPoint(window.cascadeTopLeft(from: NSPoint(x: last.frame.minX, y: last.frame.maxY))) }
        }
        trackers = [
            Tracker { [weak self] in self?.updateLook() },
            Tracker { [weak self] in self?.updatePage() },
            Tracker { [weak self] in self?.updateTitle() },
            Tracker { [weak self] in
                guard let model = self?.model, model.isFresh, app.hasReopened, app.chat.isAgentLoaded else { return }
                Task { await model.showLatest() }
            },
            Tracker { [weak self] in self?.updateInspector() },
        ]
        panel = PanelSheet(app: app, model: model, window: window)
        if !app.options.isBackground { gestures = WindowGestures(self) }
    }

    required init?(coder: NSCoder) { nil }

    func present() {
        (window as? PrismWindow)?.present()
        if model.page == .chat { chat.focusComposer() }
    }

    func windowWillClose(_ notification: Notification) {
        // Another window can have the same conversation, with a newer draft.
        if model.composer.isUnsaved { model.composer.saveNow() }
        app.voice.leave(model.composer)
        chat.savePosition()
        trackers = []
        panel = nil
        gestures = nil
        app.windowClosed(self)
    }

    /// Closing the window of a voice chat ends the chat, so the app asks first.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard app.voice.call.status != .idle, app.voice.call.thread == model.thread || isLastWithCall, !app.options.isBackground else { return true }
        let alert = NSAlert()
        alert.messageText = "End the voice chat?"
        alert.informativeText = "The voice chat ends when this window closes."
        alert.addButton(withTitle: "End Voice Chat")
        alert.addButton(withTitle: "Cancel")
        alert.beginSheetModal(for: sender) { [weak self] response in
            guard response == .alertFirstButtonReturn, let self else { return }
            Task {
                await self.app.voice.call.stop()
                self.close()
            }
        }
        return false
    }

    /// True when no other window or panel can end the call.
    private var isLastWithCall: Bool {
        let isInQuickAsk = app.quickAsk.window?.isVisible == true && app.quickAsk.model.thread == app.voice.call.thread
        return app.windows.allSatisfy { $0 === self } && !isInQuickAsk
    }

    // MARK: Look

    private func updateLook() {
        guard let window else { return }
        let theme = app.theme
        window.appearance = NSAppearance(named: theme.isLight ? .aqua : .darkAqua)
        let transparency = min(max(app.settings[Settings.windowTransparency], 0), 0.6)
        window.isOpaque = transparency == 0
        window.backgroundColor = theme.background.nsColor.withAlphaComponent(1 - transparency)
        window.titlebarSeparatorStyle = app.settings[Settings.interfaceStyle] == .solid ? .line : .none
        setBlur(transparency > 0 && app.settings[Settings.backgroundBlur], in: window)
        window.toolbar?.isVisible = app.settings[Settings.toolbar] == .always
    }

    private func setBlur(_ isOn: Bool, in window: NSWindow) {
        let old = content.view.subviews.first { $0 is NSVisualEffectView }
        if !isOn { old?.removeFromSuperview() }
        guard isOn, old == nil else { return }
        let view = NSVisualEffectView(frame: content.view.bounds)
        view.material = .underWindowBackground
        view.blendingMode = .behindWindow
        view.autoresizingMask = [.width, .height]
        content.view.addSubview(view, positioned: .below, relativeTo: nil)
    }

    private func updateTitle() {
        window?.title = pageTitle
        let folder = model.folder
        window?.subtitle = model.page == .chat ? folder.map { ($0 as NSString).abbreviatingWithTildeInPath } ?? "" : ""
    }

    private var pageTitle: String {
        switch model.page {
        case .chat: model.title
        case .tasks: "Tasks"
        case .activity: "Activity"
        case .computer: "Computer"
        case .extensionPage(let id, let page): app.chat.extensions.first { $0.id == id }?.pages.first { $0.name == page }?.title ?? page
        }
    }

    // MARK: Pages

    private func updateInspector() {
        let isHidden = model.computer == nil || model.page != .chat
        guard inspector.isCollapsed != isHidden else { return }
        if !isHidden, inspector.viewController.children.isEmpty {
            let panel = hosted { [app, model] in ComputerPanel(app: app, window: model) }
            inspector.viewController.addChild(panel)
            panel.view.frame = inspector.viewController.view.bounds
            panel.view.autoresizingMask = [.width, .height]
            inspector.viewController.view.addSubview(panel.view)
        }
        if app.settings[Settings.animation] == .off || app.options.isBackground { inspector.isCollapsed = isHidden } else { inspector.animator().isCollapsed = isHidden }
    }

    private func updatePage() {
        let page = model.page
        guard page != shownPage else { return }
        shownPage = page
        let next: NSViewController = switch page {
        case .chat: chat
        case .tasks: hosted { [app, model] in TasksPage(app: app, window: model) }
        case .activity: hosted { [app, model] in ActivityPage(app: app, window: model) }
        case .computer:
            if let takeover = model.takeover {
                hosted { [app, model] in ComputerTakeoverView(app: app, takeover: takeover) { model.page = .chat } }
            } else {
                hosted { [app, model] in ComputerPage(app: app, computer: model.computer) }
            }
        case .extensionPage(let id, let name): ExtensionPageController(app: app, window: model, id: id, page: name)
        }
        pageView?.view.removeFromSuperview()
        pageView?.removeFromParent()
        content.addChild(next)
        next.view.frame = content.view.bounds
        next.view.autoresizingMask = [.width, .height]
        content.view.addSubview(next.view)
        pageView = next
        if next === chat { chat.focusComposer() }
    }

    private func hosted(_ content: @escaping () -> some View) -> NSViewController {
        let host = NSHostingController(rootView: Themed(app: app, content: content))
        host.sizingOptions = []
        return host
    }

    /// The transcript on the screen: the conversation's, or an extension page's.
    var transcript: TranscriptView? { model.page == .chat ? chat.transcript.isHidden ? nil : chat.transcript : (pageView as? ExtensionPageController)?.transcript }

    var openSheet: NSWindow? { panel?.sheet }

    // MARK: Sidebar

    var isSidebarShown: Bool { !sidebar.isCollapsed }

    func toggleSidebar() {
        guard app.settings[Settings.animation] != .off, !app.options.isBackground else {
            sidebar.isCollapsed.toggle()
            return
        }
        sidebar.animator().isCollapsed.toggle()
    }

    func chooseFolder() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.prompt = "Start Here"
        panel.message = "The agent works in this folder."
        guard let window, !app.options.isBackground else { return }
        panel.beginSheetModal(for: window) { [model] response in
            if response == .OK, let url = panel.url { model.newConversation(folder: url.path(percentEncoded: false)) }
        }
    }

    // MARK: Toolbar

    private static let new = NSToolbarItem.Identifier("new-conversation")
    private static let search = NSToolbarItem.Identifier("palette")

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.flexibleSpace, .toggleSidebar, .sidebarTrackingSeparator, .flexibleSpace, Self.search, Self.new]
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { toolbarDefaultItemIdentifiers(toolbar) }

    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        guard let command = AppCommand.all.first(where: { $0.id == id.rawValue }) else { return nil }
        let item = NSToolbarItem(itemIdentifier: id)
        item.label = command.title
        item.toolTip = command.title + (command.shortcut(in: app.settings).map { " (\($0.symbols))" } ?? "")
        item.image = NSImage(systemSymbolName: command.symbol, accessibilityDescription: command.title)
        item.isBordered = true
        item.target = self
        item.action = #selector(runToolbarItem(_:))
        return item
    }

    @objc private func runToolbarItem(_ item: NSToolbarItem) {
        if let command = command(of: item) { command.run(context) }
    }

    func validateToolbarItem(_ item: NSToolbarItem) -> Bool { command(of: item) != nil }

    private var context: AppCommand.Context { AppCommand.Context(app: app, controller: self) }

    /// The command behind a button, when it is available now.
    private func command(of item: NSToolbarItem) -> AppCommand? {
        AppCommand.all.first { $0.id == item.itemIdentifier.rawValue && $0.isEnabled(context) }
    }

    @objc override func newWindowForTab(_ sender: Any?) { app.openWindow(tabOf: window) }
}
