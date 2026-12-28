import AppKit
import ImageIO
import PrismRuntime
import PrismText
import PrismTranscript

/// An image in a message. It is decoded off the main thread at the size it shows.
@MainActor
final class ImageSlot: NSView, SlotView {
    private let app: AppModel
    private let sized: (String) -> Void
    private static let empty = NSColor.gray.withAlphaComponent(0.12).cgColor
    private var shown: SlotContent?
    private var loading: Task<Void, Never>?

    init(app: AppModel, sized: @escaping (String) -> Void) {
        self.app = app
        self.sized = sized
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 10
        layer?.cornerCurve = .continuous
        layer?.masksToBounds = true
        layer?.contentsGravity = .resizeAspect
        layer?.backgroundColor = Self.empty
    }

    required init?(coder: NSCoder) { nil }
    /// A click opens the image, which the transcript does. An image that did not load takes the click to try again.
    override func hitTest(_ point: NSPoint) -> NSView? { retry != nil && frame.contains(point) ? self : nil }
    override func mouseUp(with event: NSEvent) { retry?() }
    override func accessibilityPerformPress() -> Bool {
        retry?()
        return retry != nil
    }

    private lazy var words: NSTextField = {
        let field = NSTextField(wrappingLabelWithString: "")
        field.alignment = .center
        field.textColor = .secondaryLabelColor
        field.font = .preferredFont(forTextStyle: .callout)
        addSubview(field)
        return field
    }()
    private var retry: (() -> Void)?

    private func fail(_ text: String, retry: (() -> Void)?) {
        words.stringValue = text
        words.isHidden = false
        self.retry = retry
        setAccessibilityRole(retry == nil ? .image : .button)
        setAccessibilityLabel(text)
        needsLayout = true
    }

    override func layout() {
        super.layout()
        guard retry != nil || shown != nil, words.superview != nil, !words.isHidden else { return }
        let height = words.sizeThatFits(NSSize(width: bounds.width - 24, height: .infinity)).height
        words.frame = NSRect(x: 12, y: (bounds.height - height) / 2, width: bounds.width - 24, height: height)
    }

    var isReusable: Bool { true }

    func show(_ content: SlotContent) -> Bool {
        guard content != shown else { return true }
        switch content {
        case .image, .dataImage: break
        default: return false
        }
        load(content)
        return true
    }

    private func load(_ content: SlotContent) {
        shown = content
        loading?.cancel()
        retry = nil
        words.isHidden = true
        layer?.contents = nil
        layer?.backgroundColor = Self.empty
        switch content {
        case .image(let file):
            setAccessibilityElement(true)
            setAccessibilityRole(.image)
            setAccessibilityLabel(file.filename)
            loading = Task { [weak self, client = app.chat.client] in
                do {
                    let url = try await FileCache.shared.file(file, from: client)
                    await self?.display(id: file.id) { CGImageSourceCreateWithURL(url as CFURL, nil) }
                } catch {
                    guard !Task.isCancelled else { return }
                    if (error as? RuntimeError)?.isMissing == true { return self?.fail("\(file.filename) is no longer there", retry: nil) ?? () }
                    self?.fail("\(file.filename) could not be loaded. Click to try again.") { self?.load(content) }
                }
            }
        case .dataImage(let text, let alt):
            setAccessibilityElement(true)
            setAccessibilityRole(.image)
            setAccessibilityLabel(alt)
            loading = Task { [weak self] in
                await self?.display(id: nil) {
                    text.split(separator: ",", maxSplits: 1).last.flatMap { Data(base64Encoded: String($0)) }.flatMap { CGImageSourceCreateWithData($0 as CFData, nil) }
                }
            }
        default: break
        }
    }

    private func display(id: String?, _ source: @escaping @Sendable () -> CGImageSource?) async {
        let decoded = await Task.detached { Self.decode(source()) }.value
        guard !Task.isCancelled else { return }
        guard let (image, size) = decoded else { return fail("This image cannot be shown", retry: nil) }
        layer?.contents = image
        layer?.backgroundColor = nil
        if let id, ImageSizes.shared.set(size, for: id) { sized(id) }
    }

    private nonisolated static func decode(_ source: CGImageSource?) -> (CGImage, CGSize)? {
        guard let source, let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
            var width = properties[kCGImagePropertyPixelWidth] as? CGFloat, var height = properties[kCGImagePropertyPixelHeight] as? CGFloat
        else { return nil }
        if let turned = properties[kCGImagePropertyOrientation] as? Int, turned > 4 { swap(&width, &height) }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: min(max(width, height), 1600), kCGImageSourceShouldCacheImmediately: true,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary).map { ($0, CGSize(width: width, height: height)) }
    }
}
