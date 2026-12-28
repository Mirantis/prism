import AppKit
import SwiftUI

/// Shows the panel of a window or of Quick Ask as a sheet.
@MainActor
final class PanelSheet {
    private(set) var sheet: NSWindow?
    private let app: AppModel
    private let model: WindowModel
    private weak var window: NSWindow?
    private var tracker: Tracker?

    init(app: AppModel, model: WindowModel, window: NSWindow) {
        (self.app, self.model, self.window) = (app, model, window)
        tracker = Tracker { [weak self] in self?.update() }
    }

    private func update() {
        let panel = model.panel
        if let sheet {
            window?.endSheet(sheet)
            self.sheet = nil
        }
        guard let panel, let window else { return }
        let view = Themed(app: app) { [app, model] in
            // A sheet has a material of its own, which takes the colour of the desktop.
            PanelView(app: app, window: model, panel: panel).background(app.theme.background.color, ignoresSafeAreaEdges: .all)
        }
        let sheet = PrismWindow(contentViewController: NSHostingController(rootView: view))
        sheet.isInBackground = app.options.isBackground
        sheet.appearance = window.appearance
        sheet.preventsApplicationTerminationWhenModal = panel.holdsText
        self.sheet = sheet
        window.beginSheet(sheet)
    }
}
