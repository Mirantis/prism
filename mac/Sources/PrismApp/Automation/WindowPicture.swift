import AppKit

/// Takes a picture of one of the app's own windows, as macOS draws it. This works for a window outside every
/// display, and for the app's own windows it needs no permission.
enum WindowPicture {
    private typealias Capture = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?

    @MainActor
    static func take(_ window: NSWindow) -> Data? {
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { return nil }
        let capture = unsafeBitCast(symbol, to: Capture.self)
        let onlyThisWindow: UInt32 = 1 << 3
        let withoutShadowAtFullSize: UInt32 = 1 << 0 | 1 << 3
        guard let image = capture(.null, onlyThisWindow, UInt32(window.windowNumber), withoutShadowAtFullSize)?.takeRetainedValue() else { return nil }
        return NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    }
}
