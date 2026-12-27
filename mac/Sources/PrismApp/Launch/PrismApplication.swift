import AppKit

/// In a background run the app says that it is active, so macOS draws controls as in the app in front.
final class PrismApplication: NSApplication {
    static let isInBackground = LaunchOptions.current.isBackground

    override var isActive: Bool { Self.isInBackground || super.isActive }
    /// Whether the app took the front place from another app.
    var isInFront: Bool { super.isActive }
}
