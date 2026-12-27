import AppKit

/// A window as it was when the app quit, so it comes back the same after a restart or an update.
struct WindowState: Codable, Sendable {
    var thread: String?
    var page: WindowModel.Page
    var x: Double, y: Double, width: Double, height: Double

    @MainActor
    init?(_ controller: MainWindowController) {
        guard let frame = controller.window?.frame else { return nil }
        thread = controller.model.thread
        page = controller.model.page
        (x, y, width, height) = (frame.minX, frame.minY, frame.width, frame.height)
    }

    @MainActor
    func apply(to controller: MainWindowController) {
        if let thread { controller.model.open(thread: thread) }
        controller.model.page = page
        let frame = NSRect(x: x, y: y, width: width, height: height)
        // A display can be gone since then.
        guard !controller.app.options.isBackground, NSScreen.screens.contains(where: { $0.visibleFrame.intersects(frame.insetBy(dx: 40, dy: 40)) }) else { return }
        controller.window?.setFrame(frame, display: true)
    }
}
