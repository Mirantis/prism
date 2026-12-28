import PrismRuntime
import PrismUI
import SwiftUI

/// Whether the heartbeat runs, how often, and when it ran.
struct HeartbeatRows: View {
    let client: RuntimeClient
    let status: HeartbeatStatus
    let agent: AgentDetails
    let remote: Remote<HeartbeatStatus>
    @Environment(\.theme) private var theme

    @State private var other: String?
    @State private var isStarting = false
    /// The interval that was chosen last. The runtime tells none for a heartbeat that is off.
    @State private var chosen: Int?

    /// The runtime takes from one minute to one week.
    private static let range = 1...10_080
    private static let choices = [15, 30, 60, 120, 240, 480, 720, 1440]

    var body: some View {
        let isRunning = status.isRunning || isStarting
        let minutes = interval / 60_000
        NamedToggle(id: "heartbeat", title: "Heartbeat", note: "The agent looks at its list by itself.",
                    isOn: Binding { status.isActive } set: { on in remote.change { if on { try await client.startHeartbeat(agent) } else { try await client.stopHeartbeat() } } })
        NamedPicker(id: "heartbeat-interval", title: "Every",
                    selection: Binding { other == nil ? minutes : 0 } set: { next in if next == 0 { other = String(minutes) } else { set(next) } },
                    choices: Set(Self.choices + [minutes]).sorted().map { ($0, Self.text($0)) } + [(0, "Other…")])
        if let text = other {
            LabeledContent("Minutes") {
                HStack {
                    TextField("Minutes", text: Binding { text } set: { other = $0 }).labelsHidden().frame(width: 80).multilineTextAlignment(.trailing)
                        .control("heartbeat-minutes", "Minutes", value: text, fill: { other = $0 })
                    PressButton("set-heartbeat-minutes", "Set") { if let number = Int(text) { set(number) } }.disabled(!(Int(text).map(Self.range.contains) ?? false))
                }
            }
        }
        LabeledContent("Last run") {
            HStack {
                Text(isRunning ? "Running now" : status.lastRun?.formatted(.relative(presentation: .named)) ?? "Never")
                PressButton("run-heartbeat", "Run Now", action: runNow).disabled(isRunning)
            }
        }
        .control("heartbeat-last-run", "Last run", value: isRunning ? "running" : status.lastRun == nil ? "never" : "done")
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                await remote.refresh()
            }
        }
        if status.isActive, let next = status.nextRun { LabeledContent("Next run", value: next.formatted(date: .abbreviated, time: .shortened)) }
        if status.consecutiveErrors > 0 {
            Label("The last \(status.consecutiveErrors) runs failed.", systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color)
        }
    }

    private var interval: Int { status.intervalMs ?? chosen ?? agent.heartbeatIntervalMs ?? 28_800_000 }

    private func runNow() {
        isStarting = true
        Task {
            await remote.follow { try await client.triggerHeartbeat() }
            isStarting = false
        }
    }

    private func set(_ minutes: Int) {
        other = nil
        remote.change {
            _ = try await client.setHeartbeatInterval(ms: minutes * 60_000)
            chosen = minutes * 60_000
        }
    }

    static func text(_ minutes: Int) -> String {
        Duration.seconds(minutes * 60).formatted(.units(allowed: [.days, .hours, .minutes], width: .wide))
    }
}
