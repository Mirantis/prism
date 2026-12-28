import AppKit
import PrismText
import PrismTranscript
import SwiftUI

/// A SwiftUI view in the transcript. It tells the transcript its height, which the row then keeps.
@MainActor
final class HostedSlot: NSView, SlotView {
    private let host: NSHostingView<AnyView>
    private let make: (SlotContent, @escaping (CGFloat) -> Void) -> AnyView
    private let resized: (CGFloat) -> Void
    private var content: SlotContent

    init(content: SlotContent, body: @escaping (SlotContent, @escaping (CGFloat) -> Void) -> AnyView, resized: @escaping (CGFloat) -> Void) {
        self.content = content
        make = body
        self.resized = resized
        host = NSHostingView(rootView: body(content, resized))
        super.init(frame: .zero)
        host.sizingOptions = []
        host.safeAreaRegions = []
        host.autoresizingMask = [.width, .height]
        addSubview(host)
    }

    required init?(coder: NSCoder) { nil }

    /// The person can have typed something into it.
    var isReusable: Bool { false }

    func show(_ next: SlotContent) -> Bool {
        guard next != content else { return true }
        content = next
        host.rootView = make(next, resized)
        return true
    }
}
