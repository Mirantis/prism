import AppKit
import PrismUI

/// Prism in the menu bar: the agent's state, Quick Ask, and the newest conversations.
@MainActor
final class MenuBarItem: NSObject, NSMenuDelegate {
    private let app: AppModel
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private var tracker: Tracker?

    init(app: AppModel) {
        self.app = app
        super.init()
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        tracker = Tracker { [weak self] in self?.update() }
    }

    isolated deinit { NSStatusBar.system.removeStatusItem(item) }

    private func update() {
        let isWaiting = !app.chat.waiting.isEmpty
        let isWorking = app.chat.turns.values.contains(.running)
        item.button?.image = Self.icon(isMarked: isWaiting || isWorking)
        item.button?.setAccessibilityLabel("Prism, " + Self.state(app))
        item.button?.toolTip = "Prism: " + Self.state(app)
    }

    static func state(_ app: AppModel) -> String {
        guard app.chat.status == .connected else { return "not connected" }
        if !app.chat.waiting.isEmpty { return "waits for your answer" }
        return app.chat.turns.values.contains(.running) ? "working" : "ready"
    }

    /// The mark, with a dot while the agent works or waits.
    private static func icon(isMarked: Bool) -> NSImage {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: true) { rect in
            NSColor.black.setFill()
            let scale = rect.width * 0.88 / 19
            for points in PrismMark.polygons {
                let path = NSBezierPath()
                for (index, point) in points.enumerated() {
                    let place = NSPoint(x: rect.width * 0.06 + point.0 * scale, y: rect.height * 0.11 + point.1 * scale)
                    if index == 0 { path.move(to: place) } else { path.line(to: place) }
                }
                path.close()
                path.fill()
            }
            if isMarked { NSBezierPath(ovalIn: NSRect(x: rect.width - 6, y: 0, width: 6, height: 6)).fill() }
            return true
        }
        image.isTemplate = true
        return image
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let state = menu.addItem(withTitle: "\(app.chat.agent?.name ?? "Prism"): \(Self.state(app))", action: nil, keyEquivalent: "")
        state.isEnabled = false
        menu.addItem(.separator())
        add("Quick Ask", "quick-ask", to: menu, shortcut: Shortcut(text: app.settings[Settings.quickAskShortcut]))
        if app.canStartConversation { add("New Conversation", "new-conversation", to: menu) }
        add("Open Prism", "open-app", to: menu)
        let threads = app.chat.threads.sorted { (app.chat.waiting[$0.id] != nil ? 1 : 0, $0.updatedAt) > (app.chat.waiting[$1.id] != nil ? 1 : 0, $1.updatedAt) }.prefix(5)
        if !threads.isEmpty { menu.addItem(.sectionHeader(title: "Conversations")) }
        for thread in threads {
            let item = menu.addItem(withTitle: String(thread.displayName.prefix(50)), action: #selector(open(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = thread.id
            if app.chat.waiting[thread.id] != nil { item.badge = NSMenuItemBadge(string: "Waits for you") }
        }
        menu.addItem(.separator())
        add("Settings…", "settings", to: menu)
        menu.addItem(withTitle: "Quit Prism", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
    }

    private func add(_ title: String, _ command: String, to menu: NSMenu, shortcut: Shortcut? = nil) {
        let item = menu.addItem(withTitle: title, action: #selector(run(_:)), keyEquivalent: shortcut?.key ?? "")
        item.keyEquivalentModifierMask = shortcut?.modifiers ?? []
        item.target = self
        item.representedObject = command
    }

    @objc private func run(_ item: NSMenuItem) { if let id = item.representedObject as? String { AppCommand.run(id, app) } }
    @objc private func open(_ item: NSMenuItem) { if let id = item.representedObject as? String { app.show(thread: id) } }
}
