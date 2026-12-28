import PrismRuntime
import PrismUI
import SwiftUI

/// The computer beside the conversation.
struct ComputerPanel: View {
    let app: AppModel
    let window: WindowModel
    @State private var summary: ComputerSummary?
    @State private var error: String?
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(summary?.name ?? "Computer").font(.headline).foregroundStyle(theme.strong.color)
                Spacer()
                PressButton("computer-page", "Open the computer page", symbol: "arrow.up.left.and.arrow.down.right") { window.page = .computer }
                PressButton("computer-close", "Close", symbol: "xmark") { window.showComputer(nil) }
            }
            .buttonStyle(.borderless)
            if let summary, window.computer != nil, window.page == .chat { ComputerView(app: app, summary: summary, enlarge: window.takeControl).id(summary.id + summary.connection) }
            if let error { Text(error).foregroundStyle(theme.err.color) }
            Spacer(minLength: 0)
        }
        .padding(16)
        .task(id: window.computer) {
            // The controls of the last computer must not stay under the name of the next one.
            (summary, error) = (nil, nil)
            guard let id = window.computer else { return }
            do {
                let next = try await app.chat.client.computers().first { $0.id == id }
                guard !Task.isCancelled else { return }
                summary = next
                error = next == nil ? "This computer is not there any more." : nil
            } catch { if !Task.isCancelled { self.error = error.localizedDescription } }
        }
    }
}
