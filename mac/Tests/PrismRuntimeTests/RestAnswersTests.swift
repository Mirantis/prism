import Foundation
import Testing

@testable import PrismRuntime

/// Reads the REST answers that the backend's tests recorded. The web and terminal clients' tests read them too.
@Suite struct RestAnswersTests {
    private struct Entry: Sendable {
        let name: String
        /// Where the value is in the answer.
        var path: [String] = []
        let type: any (Decodable & Sendable).Type
    }

    private static let entries: [Entry] = [
        Entry(name: "me", type: AgentSummary.self), Entry(name: "details", path: ["agent"], type: AgentDetails.self),
        Entry(name: "threads", type: [ConversationThread].self), Entry(name: "thread", type: ConversationThread.self),
        Entry(name: "latestThread", type: ConversationThread.self), Entry(name: "createThread", type: ConversationThread.self),
        Entry(name: "threadContext", type: ContextBreakdown.self), Entry(name: "threadGoal", type: Goal.self), Entry(name: "goals", type: [Goal].self),
        Entry(name: "provider", type: ProviderStatus.self), Entry(name: "model", type: ModelInfo.self),
        Entry(name: "heartbeatModel", type: ModelOverride.self), Entry(name: "cronModel", type: ModelOverride.self),
        Entry(name: "modelSelection", type: ModelSelection.self), Entry(name: "documentHistory", type: DocumentHistory.self),
        Entry(name: "documentRevision", type: DocumentRevision.self), Entry(name: "heartbeatStatus", type: HeartbeatStatus.self),
        Entry(name: "heartbeatDelivery", type: HeartbeatDelivery.self), Entry(name: "updateStatus", type: RuntimeUpdate.self),
        Entry(name: "codingAgents", path: ["agents"], type: [CodingAgent].self), Entry(name: "chatGptStatus", type: ChatGPTSignIn.self),
        Entry(name: "tasks", type: [ScheduledTask].self), Entry(name: "webhookReceiver", type: WebhookReceiver.self),
        Entry(name: "webhooks", type: [WebhookSubscription].self), Entry(name: "slackLink", type: ChannelLink.self), Entry(name: "teamsLink", type: ChannelLink.self),
        Entry(name: "skills", type: [Skill].self), Entry(name: "plugins", type: [Plugin].self), Entry(name: "extensions", type: [Extension].self),
        Entry(name: "extensionCommands", type: [ExtensionCommand].self), Entry(name: "computers", path: ["computers"], type: [ComputerSummary].self),
        Entry(name: "usage", type: Usage.self), Entry(name: "toolCalls", type: Page<ToolCallEntry>.self), Entry(name: "webhookRuns", type: Page<WebhookRun>.self),
        Entry(name: "webhookRun", type: WebhookRun.self), Entry(name: "spending", type: SpendSummary.self), Entry(name: "spendingPeriods", type: SpendPeriods.self),
        Entry(name: "spendingThreads", type: ThreadSpendPage.self), Entry(name: "spendingThread", type: ThreadSpendDetail.self),
    ]

    /// Fields that the runtime sends only when they apply.
    private static let optional: Set<String> = [
        "thread.messages.attachments", "thread.messages.toolCalls.truncated", "toolCalls.items.truncated",
        "documentHistory.revisions.content", "documentRevision.matchesCurrent", "webhookRuns.items.delivered",
        "heartbeatStatus.intervalMs", "heartbeatStatus.nextRun", "plugins.displayName", "skills.pluginId",
        "tasks.workflow.steps.code", "tasks.workflow.steps.outputSchema", "teamsLink.slackUserId",
    ]

    /// One type reads a conversation with and without its messages, and one reads each kind of cost.
    private static func isOptional(_ place: String) -> Bool {
        if optional.contains(place) { return true }
        let parts = place.split(separator: ".")
        if parts.count == 2, ["threads", "latestThread", "createThread"].contains(parts[0]) { return parts[1] == "messages" }
        return parts.count == 3 && parts[0].hasPrefix("spending") && ["kind", "category", "model", "purpose"].contains(parts[2])
    }

    @Test func readsEveryAnswer() throws {
        let answers = try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: Fixtures.url("rest-answers.json")))
        var absent: Set<String> = []
        for entry in Self.entries {
            let json = try entry.path.reduce(#require(answers[entry.name], "\(entry.name)")) { try #require($0[$1]) }
            let value = try Wire.decoder().decode(entry.type, from: JSONEncoder().encode(json))
            Self.findAbsent(in: value, json, at: entry.name, &absent)
        }
        // A field that the runtime renamed is absent here, and the app would read it as empty.
        #expect(absent.filter { !Self.isOptional($0) }.sorted() == [])
    }

    /// Collects the fields that a type has and its answer does not.
    private static func findAbsent(in value: Any, _ json: JSONValue, at place: String, _ absent: inout Set<String>) {
        let mirror = Mirror(reflecting: value)
        switch (mirror.displayStyle, json) {
        case (.optional, _): if let child = mirror.children.first { findAbsent(in: child.value, json, at: place, &absent) }
        case (.collection, .array(let items)):
            for (child, item) in zip(mirror.children, items) { findAbsent(in: child.value, item, at: place, &absent) }
        case (.struct, .object(let fields)):
            for child in mirror.children {
                guard let name = child.label else { continue }
                if let field = fields[name] { findAbsent(in: child.value, field, at: "\(place).\(name)", &absent) } else { absent.insert("\(place).\(name)") }
            }
        default: break
        }
    }
}
