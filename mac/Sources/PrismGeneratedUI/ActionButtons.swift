import PrismRuntime
import PrismText
import PrismUI
import SwiftUI

/// The buttons of a UI. In a message, one press answers for everybody. On an extension's page each can be
/// pressed again.
public struct ActionButtons: View {
    let ui: String
    let buttons: [SlotContent.UIButton]
    let pressed: String?
    let canRepeat: Bool
    let press: (String) async throws -> Void
    let open: (URL) -> Void
    @State private var sending: String?
    @State private var error: String?
    @Environment(\.theme) private var theme

    public init(ui: String, buttons: [SlotContent.UIButton], pressed: String?, canRepeat: Bool = false,
                press: @escaping (String) async throws -> Void, open: @escaping (URL) -> Void) {
        self.ui = ui
        self.buttons = buttons
        self.pressed = pressed
        self.canRepeat = canRepeat
        self.press = press
        self.open = open
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            FlowLayout(spacing: 8) {
                ForEach(buttons, id: \.element) { button in
                    if let url = button.url {
                        PressButton("ui-link:" + button.label, button.label) { open(url) } content: { Label(button.label, systemImage: "arrow.up.right") }
                            .buttonStyle(UIButtonStyle(kind: .plain))
                    } else {
                        PressButton("ui-button:" + button.label, button.label) { send(button.element) } content: {
                            HStack(spacing: 6) {
                                if sending == button.element { ProgressView().controlSize(.mini) } else if pressed == button.element { Image(systemName: "checkmark") }
                                Text(button.label)
                            }
                        }
                        .buttonStyle(UIButtonStyle(kind: button.style == "primary" ? .primary : button.style == "danger" ? .danger : .plain))
                        .disabled(sending != nil || (pressed != nil && !canRepeat))
                    }
                }
            }
            if let error { Text(error).font(.callout).foregroundStyle(theme.err.color) }
        }
    }

    private func send(_ element: String) {
        sending = element
        error = nil
        Task {
            do { try await press(element) } catch { self.error = error.localizedDescription }
            sending = nil
        }
    }
}

/// A button inside a card.
public struct UIButtonStyle: ButtonStyle {
    public enum Kind { case plain, primary, danger }
    let kind: Kind
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var isEnabled

    public init(kind: Kind = .plain) { self.kind = kind }

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .medium))
            .lineLimit(1)
            .padding(.horizontal, 14)
            .frame(minHeight: 30)
            .foregroundStyle(kind == .primary ? theme.onFill.color : kind == .danger ? theme.err.color : theme.strong.color)
            .background(kind == .primary ? theme.fill.color : theme.selected.color, in: .capsule)
            .opacity(isEnabled ? configuration.isPressed ? 0.75 : 1 : 0.5)
            .contentShape(.capsule)
    }
}
