import AppKit
import AVFoundation
import SwiftUI
import PrismUI

/// Draws a computer's screen, and sends the pointer and the keys to it while the person has control.
public struct ScreenView: NSViewRepresentable {
    let stream: ScreenStream
    let hasControl: Bool
    let click: () -> Void
    let release: () -> Void

    public init(stream: ScreenStream, hasControl: Bool, click: @escaping () -> Void, release: @escaping () -> Void) {
        (self.stream, self.hasControl, self.click, self.release) = (stream, hasControl, click, release)
    }

    public func makeNSView(context: Context) -> ScreenSurface {
        let view = ScreenSurface()
        stream.show = { [weak view] in view?.show($0) }
        return view
    }

    public func updateNSView(_ view: ScreenSurface, context: Context) {
        view.stream = stream
        view.click = click
        view.release = release
        view.hasControl = hasControl
        view.pixels = stream.size
    }
}

public final class ScreenSurface: NSView {
    weak var stream: ScreenStream?
    var click: () -> Void = {}
    var release: () -> Void = {}
    var pixels = CGSize.zero
    var hasControl = false { didSet { if hasControl, !oldValue { window?.makeFirstResponder(self) } } }
    private let video = AVSampleBufferDisplayLayer()
    private let still = CALayer()

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.backgroundColor = .black
        for part in [still, video] {
            part.contentsGravity = .resizeAspect
            layer?.addSublayer(part)
        }
        video.videoGravity = .resizeAspect
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
        setAccessibilityLabel("The computer’s screen")
    }

    required init?(coder: NSCoder) { nil }

    func show(_ picture: ScreenStream.Picture) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        switch picture {
        case .image(let image):
            still.contents = image
            video.isHidden = true
        case .sample(let sample):
            video.isHidden = false
            if video.sampleBufferRenderer.status == .failed { video.sampleBufferRenderer.flush() }
            video.sampleBufferRenderer.enqueue(sample)
        }
        CATransaction.commit()
    }

    public override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        still.frame = bounds
        video.frame = bounds
        CATransaction.commit()
    }

    // MARK: Input

    public override var acceptsFirstResponder: Bool { hasControl }
    public override var isFlipped: Bool { true }

    public override func updateTrackingAreas() {
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self))
    }

    /// The place on the computer's screen under the pointer.
    func place(_ point: CGPoint) -> CGPoint? {
        guard pixels.width > 0, pixels.height > 0, bounds.width > 0 else { return nil }
        let scale = min(bounds.width / pixels.width, bounds.height / pixels.height)
        let x = (point.x - (bounds.width - pixels.width * scale) / 2) / scale
        let y = (point.y - (bounds.height - pixels.height * scale) / 2) / scale
        return CGPoint(x: min(max(x, 0), pixels.width - 1).rounded(), y: min(max(y, 0), pixels.height - 1).rounded())
    }

    private func move(_ event: NSEvent) {
        guard hasControl, let place = place(convert(event.locationInWindow, from: nil)) else { return }
        stream?.send(.pointer(place))
    }

    private func button(_ name: String, _ isDown: Bool, _ event: NSEvent) {
        guard hasControl else { return }
        move(event)
        stream?.send(.button(name, isDown: isDown))
    }

    public override func mouseMoved(with event: NSEvent) { move(event) }
    public override func mouseDragged(with event: NSEvent) { move(event) }
    public override func rightMouseDragged(with event: NSEvent) { move(event) }
    public override func mouseDown(with event: NSEvent) { if hasControl { button("left", true, event) } else { click() } }
    public override func mouseUp(with event: NSEvent) { button("left", false, event) }
    public override func rightMouseDown(with event: NSEvent) { button("right", true, event) }
    public override func rightMouseUp(with event: NSEvent) { button("right", false, event) }
    // The computer has three buttons, so Back and Forward of a mouse do nothing there.
    public override func otherMouseDown(with event: NSEvent) { if event.buttonNumber == 2 { button("middle", true, event) } }
    public override func otherMouseUp(with event: NSEvent) { if event.buttonNumber == 2 { button("middle", false, event) } }

    public override func scrollWheel(with event: NSEvent) {
        guard hasControl, event.scrollingDeltaY != 0 else { return super.scrollWheel(with: event) }
        stream?.send(.wheel(-event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 1 : 16)))
    }

    /// Escape gives the control back. ⌘V types this Mac's text into the computer.
    public override func keyDown(with event: NSEvent) {
        guard hasControl else { return super.keyDown(with: event) }
        if event.keyCode == 53 { return release() }
        if let input = KeyNames.input(event) { stream?.send(input) }
    }

    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard hasControl, window?.firstResponder === self, event.modifierFlags.contains(.command) else { return false }
        if event.charactersIgnoringModifiers == "v" {
            if let text = Clipboard.board.string(forType: .string) { stream?.send(.text(text)) }
            return true
        }
        guard ["c", "x", "a", "z", "f", "l", "r", "s"].contains(event.charactersIgnoringModifiers ?? ""), let input = KeyNames.input(event) else { return false }
        stream?.send(input)
        return true
    }
}
