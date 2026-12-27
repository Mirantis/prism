import AppKit
import SwiftUI

/// The named controls on the screen, so a test can read and use them without the pointer or the keyboard.
/// It holds nothing unless the app runs under automation.
@MainActor
public final class ControlRegistry {
    public static let shared = ControlRegistry()
    public var isOn = false

    public struct Control {
        public var id: String
        public var label: String
        public var value: String?
        public var isEnabled = true
        public var press: (() -> Void)?
        public var fill: ((String) -> Void)?
        weak var view: NSView?
        /// Whether any part of it shows in its window. A row that is scrolled away does not.
        public var isInView: Bool { view.map { $0.visibleRect.intersects($0.bounds) } ?? false }

        public init(id: String, label: String, value: String? = nil, press: (() -> Void)? = nil, fill: ((String) -> Void)? = nil) {
            self.id = id
            self.label = label
            self.value = value
            self.press = press
            self.fill = fill
        }
    }

    private var controls: [ObjectIdentifier: Control] = [:]

    public func set(_ control: Control, for view: NSView) {
        var control = control
        control.view = view
        controls[ObjectIdentifier(view)] = control
    }

    public func remove(_ view: NSView) { controls[ObjectIdentifier(view)] = nil }

    /// The controls of a window, in reading order.
    public func controls(in window: NSWindow) -> [Control] {
        controls = controls.filter { $0.value.view != nil }
        func place(_ control: Control) -> CGPoint {
            guard let view = control.view else { return .zero }
            let rect = view.convert(view.bounds, to: nil)
            return CGPoint(x: rect.minX, y: -rect.maxY)
        }
        return controls.values.filter { $0.view?.window === window && $0.view?.isHiddenOrHasHiddenAncestor == false }
            .map { ($0, place($0)) }
            .sorted { ($0.1.y, $0.1.x, $0.0.id) < ($1.1.y, $1.1.x, $1.0.id) }
            .map(\.0)
    }
}

/// Follows a SwiftUI control and tells the registry its current state.
private struct ControlProbe: NSViewRepresentable {
    let control: ControlRegistry.Control

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        view.setAccessibilityElement(false)
        return view
    }
    func updateNSView(_ view: NSView, context: Context) {
        var control = control
        control.isEnabled = context.environment.isEnabled
        ControlRegistry.shared.set(control, for: view)
    }
    static func dismantleNSView(_ view: NSView, coordinator: ()) { ControlRegistry.shared.remove(view) }
}

extension View {
    /// Names a control for tests and assistive apps.
    public func control(_ id: String, _ label: String = "", value: String? = nil, fill: ((String) -> Void)? = nil,
                        press: (() -> Void)? = nil) -> some View {
        accessibilityIdentifier(id).background {
            if ControlRegistry.shared.isOn {
                ControlProbe(control: .init(id: id, label: label, value: value, press: press, fill: fill))
            }
        }
    }
}
