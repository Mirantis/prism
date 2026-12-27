import Foundation
import PrismRuntime

/// The names and amounts of the Spending page.
enum SpendingWords {
    /// Whose models the money went to, in the order of the chart's colours.
    static let kinds = ["main", "coding-agent", "voice"]
    /// The sources that are listed one by one.
    static let listed = ["scheduled-tasks", "webhooks", "goals"]

    static func money(_ dollars: Double) -> String {
        dollars > 0 && dollars < 0.01 ? "< " + money(0.01) : dollars.formatted(.currency(code: "USD").presentation(.narrow).precision(.fractionLength(2)))
    }

    static func calls(_ count: Int) -> String { count == 1 ? "1 call" : "\(count.formatted()) calls" }

    static func kind(_ id: String) -> String { ["main": "Agent", "coding-agent": "Coding agent", "voice": "Voice"][id] ?? id }

    static func category(_ id: String) -> String {
        switch id {
        case "scheduled-tasks": "Tasks"
        case "coding-agent": "Coding agent"
        case "background": "Background work"
        default: id.capitalized
        }
    }

    static func purpose(_ id: String) -> String { purposes[id] ?? id }
    private static let purposes = [
        "chat": "Agent replies", "heartbeat": "Heartbeat", "cron": "Task", "goal": "Goal turns", "webhook": "Webhook run", "subagent": "Subagent",
        "early-stopping": "Step-limit summary", "compaction": "Compaction", "thread-title": "Conversation title", "feedback-gate": "Feedback check",
        "goal-gate": "Goal check", "risk-gate": "Safety check", "model-routing": "Model choice", "agent-voice": "Voice choice", "coding-agent": "Coding agent",
        "voice-chat": "Voice chat", "meeting": "Meeting", "dictation": "Dictation", "extension": "Extensions",
    ]

    static func request(_ kind: String) -> String { requests[kind] ?? "Message" }
    private static let requests = [
        "message": "Your message", "agent-message": "Message from an agent", "task-result": "Coding task result", "chat": "Conversation turn", "heartbeat": "Heartbeat",
        "cron": "Task", "webhook": "Webhook", "goal": "Goal", "voice-chat": "Voice chat", "meeting": "Meeting", "dictation": "Dictation", "compaction": "Compaction",
    ]

    /// A source without a name was deleted, or ran before runs named their source.
    static func unnamed(_ category: String, id: String?) -> String {
        guard id != nil else { return "Earlier runs" }
        return ["scheduled-tasks": "Deleted task", "webhooks": "Deleted webhook"][category] ?? "Deleted goal"
    }

    /// A model without its region and its maker.
    static func model(_ id: String) -> String { id.replacing(/^(?:[a-z]{2,6}\.)?(?:anthropic|openai)\./, with: "") }

    /// Reads each mention `<@ID:Name>` as its name. A title can end inside a mention: a cut name stays, and a cut id goes.
    static func names(_ text: String) -> String {
        text.replacing(/\s*<@[^>:\s.…]*(?=(?:\.\.\.|…)?$)/, with: "").replacing(/<@[^>:\s]+:([^>]*)(?:>|$)/) { String($0.output.1) }
    }

    /// A round top for an axis: 1, 2 or 5 times a power of ten.
    static func top(_ most: Double) -> Double {
        guard most > 0 else { return 0.01 }
        let power = pow(10, floor(log10(most)))
        return ([1, 2, 5, 10].first { $0 * power >= most } ?? 10) * power
    }
}
