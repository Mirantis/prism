import PrismComputer
import PrismRuntime
import PrismUI
import SwiftUI

/// The computer that the agent uses for this conversation, as a small live picture. A press opens it beside the conversation.
struct ComputerBar: View {
    let app: AppModel
    let window: WindowModel
    let computer: ComputerSummary
    @State private var stream: ScreenStream
    @Environment(\.theme) private var theme

    init(app: AppModel, window: WindowModel, computer: ComputerSummary) {
        (self.app, self.window, self.computer) = (app, window, computer)
        _stream = State(initialValue: ScreenStream(url: app.chat.client.webSocketURL("/api/computer", ["computer": computer.id, "quality": "preview"])))
    }

    private var title: String { "\(app.chat.agent?.name ?? "Prism") is using \(computer.id == ComputerSummary.localID ? "its computer" : computer.name)" }

    var body: some View {
        PressButton("computer-bar", title, action: open) {
            HStack(spacing: 12) {
                ZStack {
                    ScreenView(stream: stream, hasControl: false, click: open) {}.opacity(stream.hasPicture ? 1 : 0)
                    if !stream.hasPicture { Image(systemName: "display").foregroundStyle(.white.opacity(0.6)) }
                }
                .frame(width: 112, height: 63)
                .background(.black)
                .clipShape(.rect(cornerRadius: 7))
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).fontWeight(.medium).foregroundStyle(theme.strong.color)
                    Text("Click to watch or take control").foregroundStyle(theme.secondary.color)
                }
                .font(.callout)
                .lineLimit(1)
                Image(systemName: "arrow.up.left.and.arrow.down.right").foregroundStyle(theme.secondary.color).padding(.trailing, 6)
            }
            .padding(7)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .background(theme.card.color, in: .rect(cornerRadius: 13))
        .overlay { RoundedRectangle(cornerRadius: 13).stroke(theme.border.color) }
        .onAppear { stream.start() }
        .onDisappear { stream.stop() }
    }

    private func open() { window.showComputer(computer.id) }
}
