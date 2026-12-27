import PrismRuntime
import PrismUI
import SwiftUI

/// One computer in the list: whether it is there, what it needs, and who uses it.
struct ComputerRow: View {
    let app: AppModel
    let computer: ComputerSummary
    let isChosen: Bool
    let choose: () -> Void
    @Environment(\.theme) private var theme

    private var state: String {
        let connection = computer.isConnected ? "Connected" : computer.lastConnectedAt == nil && computer.kind == "remote" ? "Never connected" : "Not connected"
        let platform = computer.kind == "remote" ? computer.platform.map { ["macos": "macOS", "windows": "Windows", "linux": "Linux"][$0] ?? $0 } : "The agent’s own desktop"
        return [connection, platform].compactMap { $0 }.joined(separator: " · ")
    }

    var body: some View {
        PageRow {
            PressButton("computer:" + computer.id, computer.name, value: isChosen ? "selected" : state, action: choose) {
                HStack(spacing: 12) {
                    Image(systemName: computer.kind == "remote" ? "laptopcomputer" : "display").font(.title3).foregroundStyle(isChosen ? theme.accent.color : theme.secondary.color).frame(width: 26)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(computer.name).fontWeight(isChosen ? .semibold : .regular).foregroundStyle(theme.strong.color)
                        HStack(spacing: 6) {
                            Circle().fill(computer.isConnected ? theme.ok.color : theme.faint.color).frame(width: 7, height: 7)
                            Text(state).foregroundStyle(theme.secondary.color)
                        }
                        ForEach(computer.problems, id: \.message) { Text($0.message).foregroundStyle(theme.warn.color) }
                    }
                    .font(.callout)
                    Spacer()
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            if let thread = computer.owner?.threadId { PressButton("computer-user:" + computer.id, "In Use") { app.show(thread: thread) }.buttonStyle(.borderless).help("Opens the conversation that uses it") }
        }
    }
}
