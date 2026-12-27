import AppKit
import SwiftUI

/// The Settings window: its parts at the side, and one part beside them.
@MainActor
final class SettingsWindowController: NSWindowController {
    private static var shared: SettingsWindowController?
    static var window: NSWindow? { shared?.window }

    private let model = SettingsModel()
    private var trackers: [Tracker] = []

    static func show(_ app: AppModel, pane: SettingsPane? = nil) {
        let controller = shared ?? SettingsWindowController(app: app)
        shared = controller
        if let pane { controller.model.pane = pane }
        (controller.window as? PrismWindow)?.present()
    }

    private init(app: AppModel) {
        let window = PrismWindow(contentRect: NSRect(x: 0, y: 0, width: 820, height: 620),
                                 styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: true)
        window.isInBackground = app.options.isBackground
        window.isReleasedWhenClosed = false
        super.init(window: window)
        let split = NSSplitViewController()
        let sidebar = NSSplitViewItem(sidebarWithViewController: NSHostingController(rootView: Themed(app: app) { [model] in SettingsSidebar(model: model) }))
        sidebar.minimumThickness = 210
        sidebar.maximumThickness = 210
        sidebar.canCollapse = false
        split.addSplitViewItem(sidebar)
        let main = NSSplitViewItem(viewController: NSHostingController(rootView: Themed(app: app) { [model] in SettingsContent(app: app, model: model) }))
        main.minimumThickness = 480
        split.addSplitViewItem(main)
        window.contentViewController = split
        window.setContentSize(NSSize(width: 820, height: 620))
        window.contentMinSize = NSSize(width: 700, height: 420)
        window.toolbar = NSToolbar(identifier: "settings")
        window.toolbarStyle = .unified
        window.titlebarSeparatorStyle = .none
        if !app.options.isBackground {
            window.center()
            windowFrameAutosaveName = "settings"
        }
        trackers = [
            Tracker { [weak self] in
                guard let self else { return }
                self.window?.title = model.pane.title
            },
            Tracker { [weak self] in
                self?.window?.appearance = NSAppearance(named: app.theme.isLight ? .aqua : .darkAqua)
                self?.window?.backgroundColor = app.theme.background.nsColor
            },
        ]
    }

    required init?(coder: NSCoder) { nil }
}
