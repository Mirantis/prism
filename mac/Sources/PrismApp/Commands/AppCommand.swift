import AppKit

/// Something a person can do from a menu, a shortcut, ⌘K or an automated test. Each is written once, in `all`.
@MainActor
struct AppCommand: Identifiable {
    enum Menu: String, CaseIterable { case app = "Prism", file = "File", edit = "Edit", view = "View", conversation = "Conversation", window = "Window", help = "Help" }

    struct Context {
        let app: AppModel
        let controller: MainWindowController?
        var window: WindowModel? { controller?.model }
    }

    let id: String
    let title: String
    let menu: Menu
    /// Commands with another number are in another group of the menu.
    let group: Int
    let shortcut: Shortcut?
    let symbol: String
    let isEnabled: @MainActor (Context) -> Bool
    let isOn: (@MainActor (Context) -> Bool)?
    let run: @MainActor (Context) -> Void

    init(_ id: String, _ title: String, _ menu: Menu, _ group: Int = 0, _ shortcut: Shortcut? = nil, symbol: String = "",
         isEnabled: @escaping @MainActor (Context) -> Bool = { _ in true }, isOn: (@MainActor (Context) -> Bool)? = nil, run: @escaping @MainActor (Context) -> Void) {
        self.id = id
        self.title = title
        self.menu = menu
        self.group = group
        self.shortcut = shortcut
        self.symbol = symbol
        self.isEnabled = isEnabled
        self.isOn = isOn
        self.run = run
    }

    /// The person's own shortcut, or the standard one. An empty text turns the shortcut off.
    func shortcut(in settings: SettingsStore) -> Shortcut? {
        guard let text = settings[Settings.shortcuts][id] else { return shortcut }
        return Shortcut(text: text)
    }

    static func context(_ app: AppModel) -> Context { Context(app: app, controller: app.currentWindow) }

    /// Runs a command by its id. False when there is none or it is not available now.
    @discardableResult
    static func run(_ id: String, _ app: AppModel) -> Bool {
        let context = context(app)
        guard let command = all.first(where: { $0.id == id }), command.isEnabled(context) else { return false }
        command.run(context)
        return true
    }
}
