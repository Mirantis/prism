import PrismChat
import PrismRuntime
import PrismUI
import SwiftUI

/// The agent's name and the state of the connection, at the end of the sidebar.
struct AgentFooter: View {
    let chat: ChatModel
    /// What the runtime says that the agent does. It covers work without a conversation, such as a heartbeat.
    @State private var activity: String?
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            Circle().fill(color).frame(width: 8, height: 8)
            Text(chat.agent?.name ?? "Prism").fontWeight(.medium).lineLimit(1)
            Spacer(minLength: 0)
            Text(status).font(.callout).foregroundStyle(theme.secondary.color)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .task(id: chat.status) {
            while chat.status == .connected, !Task.isCancelled {
                // Nobody reads the footer of a covered window.
                if activity == nil || NSApp.occlusionState.contains(.visible) { activity = try? await chat.client.details().status }
                try? await Task.sleep(for: .seconds(30))
            }
        }
        .accessibilityElement(children: .combine)
        .control("connection", "Connection", value: status)
    }

    private var status: String {
        switch chat.status {
        case .connected: !chat.turns.isEmpty || activity == "RUNNING" ? "Working" : ""
        case .connecting: "Connecting…"
        case .disconnected: "Disconnected"
        case .unsupported: "Update needed"
        }
    }

    private var color: Color {
        switch chat.status {
        case .connected: theme.ok.color
        case .connecting: theme.warn.color
        case .disconnected, .unsupported: theme.err.color
        }
    }
}
