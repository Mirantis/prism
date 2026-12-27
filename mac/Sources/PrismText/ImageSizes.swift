import Foundation

/// The size of each image the app has loaded, so a message gets the right height at once the next time.
public final class ImageSizes: @unchecked Sendable {
    public static let shared = ImageSizes()
    private let lock = NSLock()
    private var sizes: [String: CGSize] = [:]

    public func size(of id: String) -> CGSize? { lock.withLock { sizes[id] } }

    /// True when the size is new, so the message needs a new layout.
    @discardableResult
    public func set(_ size: CGSize, for id: String) -> Bool {
        lock.withLock {
            guard size.width > 0, size.height > 0, sizes[id] != size else { return false }
            sizes[id] = size
            return true
        }
    }
}
