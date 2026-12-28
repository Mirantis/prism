import PrismUI
import SwiftUI

/// The buttons over the Quick Ask panel's conversation.
struct QuickAskBar: View {
    let app: AppModel
    let window: WindowModel
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 14) {
            PrismMark().frame(width: 16, height: 14)
            Text(window.thread == nil ? "Quick Ask" : window.title).fontWeight(.medium).foregroundStyle(theme.strong.color).lineLimit(1)
            Spacer()
            PressButton("quick-screenshot", "Attach a screenshot", symbol: "camera.viewfinder") { app.quickAsk.attachScreenshot() }
            if window.thread != nil {
                PressButton("quick-new", "New question", symbol: "square.and.pencil") { window.open(thread: nil) }
                PressButton("quick-open", "Open in a window", symbol: "macwindow") { app.quickAsk.openInWindow() }
            }
            PressButton("quick-close", "Close", symbol: "xmark") { app.quickAsk.close() }
        }
        .buttonStyle(.borderless)
        .padding(.horizontal, 6)
        .frame(height: 30)
    }
}
