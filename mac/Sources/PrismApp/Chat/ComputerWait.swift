import PrismRuntime
import PrismUI
import SwiftUI

/// Shows that this conversation waits for a computer that other work holds.
struct ComputerWait: View {
    let app: AppModel
    let thread: String
    @State private var held: ComputerStatus?
    @State private var problem: String?
    @Environment(\.theme) private var theme

    /// The computers that other work holds now.
    private var busy: [String] { app.chat.computer?.computers?.filter { $0.owner != nil && $0.owner?.threadId != thread }.map(\.id) ?? [] }

    var body: some View {
        Group {
            if let held {
                HStack(spacing: 10) {
                    Image(systemName: "hourglass").foregroundStyle(theme.secondary.color)
                    Text(problem ?? "Waiting for the computer")
                    if let other = held.owner?.threadId { PressButton("wait-open", "Open the Active Conversation") { app.show(thread: other) } }
                    PressButton("wait-stop", "Stop Its Task") { stop(held.computerId ?? ComputerSummary.localID) }
                }
                .buttonStyle(.borderless)
                .font(.callout)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(theme.card.color, in: .rect(cornerRadius: 12))
                .overlay { RoundedRectangle(cornerRadius: 12).stroke(theme.border.color) }
                .control("computer-wait", problem ?? "Waiting for the computer")
            }
        }
        // The runtime tells each change of a computer, and its line is read again then.
        .task(id: [app.chat.computer?.hashValue ?? 0, thread.hashValue]) { await read() }
    }

    private func read() async {
        for id in busy {
            guard let status = try? await app.chat.client.computer(id), status.waiting?.contains(where: { $0.threadId == thread }) == true else { continue }
            held = status
            return
        }
        if !Task.isCancelled { (held, problem) = (nil, nil) }
    }

    private func stop(_ id: String) {
        Task {
            do { try await app.chat.client.computer(id, "stop") } catch { problem = error.localizedDescription }
        }
    }
}
