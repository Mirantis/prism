import AppKit

/// Two things that a window does with the pointer: a swipe shows or hides the sidebar, and the toolbar can show only
/// while the pointer is at the top.
@MainActor
final class WindowGestures {
    private var monitor: Any?
    private var travel = CGSize.zero
    private var isSwipe = false

    init(_ controller: MainWindowController) {
        controller.window?.acceptsMouseMovedEvents = true
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.scrollWheel, .mouseMoved]) { [weak self, weak controller] event in
            guard let self, let controller, event.window === controller.window else { return event }
            if event.type == .mouseMoved { showToolbar(event, controller) } else { swipe(event, controller) }
            return event
        }
    }

    isolated deinit { if let monitor { NSEvent.removeMonitor(monitor) } }

    private func swipe(_ event: NSEvent, _ controller: MainWindowController) {
        guard event.hasPreciseScrollingDeltas, controller.app.settings[Settings.swipeSidebar] else { return }
        if event.phase == .began {
            travel = .zero
            isSwipe = !scrollsSideways(event)
        }
        guard isSwipe, event.phase == .changed else { return }
        travel.width += event.scrollingDeltaX
        travel.height += abs(event.scrollingDeltaY)
        guard travel.height < 30 else { return isSwipe = false }
        guard abs(travel.width) > 60 else { return }
        isSwipe = false
        // A swipe to the right pulls the sidebar in from the left edge.
        if (travel.width > 0) != controller.isSidebarShown { controller.toggleSidebar() }
    }

    /// Whether the content under the pointer takes the sideways movement, as wide code and tables do.
    private func scrollsSideways(_ event: NSEvent) -> Bool {
        var view = event.window?.contentView?.hitTest(event.locationInWindow)
        while let current = view {
            if let scroll = current as? NSScrollView, let content = scroll.documentView, content.frame.width > scroll.contentView.bounds.width + 1 { return true }
            view = current.superview
        }
        return false
    }

    private func showToolbar(_ event: NSEvent, _ controller: MainWindowController) {
        guard controller.app.settings[Settings.toolbar] == .hover, let window = controller.window, let toolbar = window.toolbar else { return }
        let depth = window.frame.height - event.locationInWindow.y
        let isShown = toolbar.isVisible ? depth < 80 : depth < 30
        if toolbar.isVisible != isShown { toolbar.isVisible = isShown }
    }
}
