import AppKit

/// A window that a background run keeps outside every display. It still draws, so pictures of it are true, and it
/// looks active without taking the keyboard from the app in front.
final class PrismWindow: NSWindow {
    var isInBackground = false
    private static let outside = NSPoint(x: -30_000, y: -30_000)

    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        isInBackground ? frameRect : super.constrainFrameRect(frameRect, to: screen)
    }
    override var isKeyWindow: Bool { isInBackground ? isVisible : super.isKeyWindow }
    override var isMainWindow: Bool { isInBackground ? isVisible : super.isMainWindow }
    override var canBecomeKey: Bool { true }
    /// macOS moves the parent of a sheet onto a display, so a background window keeps its place.
    override func setFrameOrigin(_ point: NSPoint) {
        super.setFrameOrigin(isInBackground && sheetParent == nil ? Self.outside : point)
    }

    func present() {
        guard isInBackground else {
            makeKeyAndOrderFront(nil)
            NSApp.activate()
            return
        }
        collectionBehavior = [.transient, .ignoresCycle]
        setFrameOrigin(Self.outside)
        orderFrontRegardless()
        // Tells the window's own views only. The app in front keeps the keyboard.
        becomeKey()
        becomeMain()
    }
}
