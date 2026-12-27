import SwiftUI

/// A button with a name for tests.
public struct PressButton<Content: View>: View {
    let id: String
    let name: String
    let value: String?
    let role: ButtonRole?
    let action: () -> Void
    let content: Content

    public init(_ id: String, _ name: String, value: String? = nil, role: ButtonRole? = nil, action: @escaping () -> Void, @ViewBuilder content: () -> Content) {
        self.id = id
        self.name = name
        self.value = value
        self.role = role
        self.action = action
        self.content = content()
    }

    public var body: some View {
        Button(role: role, action: action) { content }
            .accessibilityLabel(name)
            .control(id, name, value: value, press: action)
    }
}

extension PressButton where Content == Text {
    public init(_ id: String, _ title: String, role: ButtonRole? = nil, action: @escaping () -> Void) {
        self.init(id, title, role: role, action: action) { Text(title) }
    }
}

extension PressButton where Content == Image {
    /// A button that shows a symbol. Its name is also its help tag.
    public init(_ id: String, _ name: String, symbol: String, action: @escaping () -> Void) {
        self.init(id, name, action: action) { Image(systemName: symbol) }
    }
}
