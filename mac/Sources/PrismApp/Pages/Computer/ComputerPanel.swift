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
            guard let id = window.computer else { return summary = nil }
            do {
                summary = try await app.chat.client.computers().first { $0.id == id }
                error = summary == nil ? "This computer is not there any more." : nil
            } catch { self.error = error.localizedDescription }
        }
    }
}
