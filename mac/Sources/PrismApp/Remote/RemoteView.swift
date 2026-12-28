import PrismUI
import SwiftUI

/// Reads a value when it shows, then draws it. Until then it says that it loads, or why it can't.
struct RemoteView<Value: Sendable, Content: View>: View {
    let remote: Remote<Value>
    @ViewBuilder let content: (Value) -> Content
    @Environment(\.theme) private var theme

    var body: some View {
        Group {
            if let error = remote.error {
                HStack {
                    Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color).fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    PressButton("retry", "Try Again") { Task { await remote.load() } }
                }
                .control("remote-error", error)
            }
            if let value = remote.value { content(value).disabled(remote.isBusy) } else if remote.error == nil { ProgressView().controlSize(.small).frame(maxWidth: .infinity) }
        }
        .task(id: ObjectIdentifier(remote)) { await remote.load() }
    }
}
