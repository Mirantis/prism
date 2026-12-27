import AppKit

/// The menu bar, made from the command table and the standard items of macOS.
@MainActor
final class MainMenu: NSObject, NSMenuItemValidation {
    private let app: AppModel
    private var tracker: Tracker?

    init(app: AppModel) {
        self.app = app
        super.init()
        tracker = Tracker { [weak self] in self?.build() }
    }

    private func build() {
        let bar = NSMenu()
        for menu in AppCommand.Menu.allCases {
            let item = NSMenuItem()
            item.submenu = make(menu)
            bar.addItem(item)
        }
        NSApp.mainMenu = bar
    }

    private func make(_ kind: AppCommand.Menu) -> NSMenu {
        let menu = NSMenu(title: kind.rawValue)
        switch kind {
        case .app:
            add("About Prism", #selector(NSApplication.orderFrontStandardAboutPanel(_:)), to: menu)
        case .edit:
            add("Undo", Selector(("undo:")), "z", to: menu)
            add("Redo", Selector(("redo:")), "z", [.command, .shift], to: menu)
            menu.addItem(.separator())
            add("Cut", #selector(NSText.cut(_:)), "x", to: menu)
            add("Copy", #selector(NSText.copy(_:)), "c", to: menu)
            add("Paste", #selector(NSText.paste(_:)), "v", to: menu)
            add("Paste and Match Style", #selector(NSTextView.pasteAsPlainText(_:)), "v", [.command, .option, .shift], to: menu)
            add("Delete", #selector(NSText.delete(_:)), to: menu)
            add("Select All", #selector(NSText.selectAll(_:)), "a", to: menu)
        case .window:
            add("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m", to: menu)
            add("Zoom", #selector(NSWindow.performZoom(_:)), to: menu)
            menu.addItem(.separator())
            add("Bring All to Front", #selector(NSApplication.arrangeInFront(_:)), to: menu)
            NSApp.windowsMenu = menu
        case .help: NSApp.helpMenu = menu
        default: break
        }
        var group: Int?
        for command in AppCommand.all where command.menu == kind {
            if group != command.group, !menu.items.isEmpty { menu.addItem(.separator()) }
            group = command.group
            menu.addItem(item(for: command))
        }
        if kind == .view {
            menu.addItem(.separator())
            add("Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control], to: menu)
        }
        if kind == .app {
            menu.addItem(.separator())
            let services = NSMenuItem(title: "Services", action: nil, keyEquivalent: "")
            services.submenu = NSMenu()
            NSApp.servicesMenu = services.submenu
            menu.addItem(services)
            menu.addItem(.separator())
            add("Hide Prism", #selector(NSApplication.hide(_:)), "h", to: menu)
            add("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option], to: menu)
            add("Show All", #selector(NSApplication.unhideAllApplications(_:)), to: menu)
            menu.addItem(.separator())
            add("Quit Prism", #selector(NSApplication.terminate(_:)), "q", to: menu)
        }
        return menu
    }

    private func add(_ title: String, _ action: Selector, _ key: String = "", _ modifiers: NSEvent.ModifierFlags = .command, to menu: NSMenu) {
        let item = menu.addItem(withTitle: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
    }

    private func item(for command: AppCommand) -> NSMenuItem {
        let shortcut = command.shortcut(in: app.settings)
        let item = NSMenuItem(title: command.title, action: #selector(run(_:)), keyEquivalent: shortcut?.key ?? "")
        item.keyEquivalentModifierMask = shortcut?.modifiers ?? []
        item.target = self
        item.representedObject = command.id
        if !command.symbol.isEmpty { item.image = NSImage(systemSymbolName: command.symbol, accessibilityDescription: nil) }
        return item
    }

    @objc private func run(_ item: NSMenuItem) {
        if let id = item.representedObject as? String { AppCommand.run(id, app) }
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard let command = AppCommand.all.first(where: { $0.id == item.representedObject as? String }) else { return true }
        let context = AppCommand.context(app)
        item.state = command.isOn?(context) == true ? .on : .off
        return command.isEnabled(context)
    }
}
