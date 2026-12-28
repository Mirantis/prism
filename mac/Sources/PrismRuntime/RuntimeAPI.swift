import Foundation

extension Encodable {
    /// This value as JSON, for a request's body.
    public var json: JSONValue {
        (try? Wire.encoder().encode(self)).flatMap { try? JSONDecoder().decode(JSONValue.self, from: $0) } ?? .null
    }
}

/// Wraps an optional string so that `nil` is sent as `null`, which clears a setting.
private func nullable(_ text: String?) -> JSONValue { text.map(JSONValue.string) ?? .null }
private func pathPart(_ part: String) -> String { RuntimeClient.escaped(part) }

// MARK: Conversations

extension RuntimeClient {
    public func me() async throws -> AgentSummary { try await call("GET", "/agents/me") }

    public func threads(of agent: AgentSummary, limit: Int = 200) async throws -> [ConversationThread] {
        let answer: Lenient<ConversationThread> = try await call(
            "GET", "/agents/threads",
            query: ["agentId": agent.agentId, "userId": agent.userId, "limit": String(limit), "threadSource": "DATABASE"])
        return answer.elements
    }

    /// The newest conversation. The runtime makes one when there is none.
    public func latestThread(of agent: AgentSummary) async throws -> ConversationThread {
        try await call("POST", "/agents/threads/get-or-create-latest", body: ["agentId": .string(agent.agentId), "userId": .string(agent.userId)])
    }

    /// Starts a conversation. The runtime gives the newest one while nobody wrote in it.
    public func createThread(of agent: AgentSummary) async throws -> ConversationThread {
        try await call("POST", "/agents/threads", body: ["agentId": .string(agent.agentId), "userId": .string(agent.userId)])
    }

    /// Starts a conversation whose commands run in a folder of the runtime's computer.
    public func createThread(of agent: AgentSummary, folder: String) async throws -> ConversationThread {
        struct Started: Decodable, Sendable { let threadId: String }
        let started: Started = try await call("POST", "/threads", body: ["workspaceRoot": .string(folder)])
        return try await thread(started.threadId, of: agent, limit: 1)
    }

    /// The newest `limit` messages, or the ones before the message `before`.
    public func thread(_ id: String, of agent: AgentSummary, limit: Int = 50, before: String? = nil) async throws -> ConversationThread {
        try await call("GET", "/agents/threads/\(pathPart(id))",
                       query: ["agentId": agent.agentId, "userId": agent.userId, "limit": String(limit), "before": before])
    }

    public func compact(thread: String) async throws { try await run("POST", "/agents/threads/\(pathPart(thread))/compact", body: [:]) }
    public func changes(thread: String) async throws -> WorkspaceChanges { try await call("GET", "/agents/threads/\(pathPart(thread))/diff") }
    public func contextBreakdown(thread: String) async throws -> ContextBreakdown { try await call("GET", "/agents/threads/\(pathPart(thread))/context") }

    public func upload(_ file: Data, name: String, type: String, thread: String?) async throws -> Attachment {
        try await upload("/agents/attachments", file: file, name: name, type: type, fields: thread.map { ["threadId": $0] } ?? [:])
    }
    public func deleteAttachment(_ id: String) async throws { try await run("DELETE", "/agents/attachments/\(pathPart(id))") }
    public func attachment(_ id: String) async throws -> Data { try await data("GET", "/agents/attachments/\(pathPart(id))") }

    public struct CardAnswer: Decodable, Sendable { public let card: QuestionCard }
    public func answer(card id: String, _ answers: [QuestionCard.Answer]) async throws -> QuestionCard {
        let answer: CardAnswer = try await call("POST", "/agents/question-cards/\(pathPart(id))/answer", body: ["answers": answers.json])
        return answer.card
    }

    public struct UIAnswer: Decodable, Sendable { public let ui: GeneratedUI }
    public func press(ui id: String, element: String) async throws -> GeneratedUI {
        let answer: UIAnswer = try await call("POST", "/agents/generated-ui/\(pathPart(id))/press", body: ["elementId": .string(element)])
        return answer.ui
    }

    public func goal(thread: String) async throws -> Goal? { try await call("GET", "/agents/threads/\(pathPart(thread))/goal") }
    public func goals() async throws -> [Goal] { try await call("GET", "/agents/goals") }
    public func createGoal(thread: String, objective: String) async throws -> Goal {
        try await call("POST", "/agents/goals", body: ["threadId": .string(thread), "objective": .string(objective), "originChannel": "websocket"])
    }
    public func stopGoal(_ id: String) async throws -> Goal { try await call("DELETE", "/agents/goals/\(pathPart(id))") }
    public func pauseGoal(_ id: String) async throws -> Goal { try await call("POST", "/agents/goals/\(pathPart(id))/pause", body: [:]) }
    public func resumeGoal(_ id: String) async throws -> Goal { try await call("POST", "/agents/goals/\(pathPart(id))/resume", body: [:]) }

    public func feedbackAvailable() async throws -> Bool {
        let answer: JSONValue = try await call("GET", "/agents/feedback")
        return answer["available"]?.bool ?? false
    }
    public func sendFeedback(kind: String, text: String) async throws { try await run("POST", "/agents/feedback", body: ["kind": .string(kind), "text": .string(text)]) }
}

// MARK: The agent

extension RuntimeClient {
    private struct Details: Decodable, Sendable { let agent: AgentDetails }
    public func details() async throws -> AgentDetails {
        let answer: Details = try await call("GET", "/agents/details")
        return answer.agent
    }
    public func rename(_ name: String) async throws -> AgentSummary { try await call("PATCH", "/agents/name", body: ["name": .string(name)]) }
    public func setVerbose(_ on: Bool) async throws { try await run("PATCH", "/agents/verbose", body: ["verbose": .bool(on)]) }
    public func setLockedIn(_ on: Bool) async throws { try await run("PATCH", "/agents/locked-in", body: ["lockedIn": .bool(on)]) }

    public func provider() async throws -> ProviderStatus { try await call("GET", "/agents/llm-provider") }
    public func model() async throws -> ModelInfo { try await call("GET", "/agents/model") }
    public func setModel(_ model: String?) async throws -> ModelInfo { try await call("PATCH", "/agents/model", body: ["model": nullable(model)]) }
    /// `scope` is `heartbeat` or `cron`.
    public func modelOverride(_ scope: String) async throws -> ModelOverride { try await call("GET", "/agents/\(scope)-model") }
    public func setModelOverride(_ scope: String, _ model: String?) async throws -> ModelOverride {
        try await call("PATCH", "/agents/\(scope)-model", body: ["model": nullable(model)])
    }
    public func modelSelection() async throws -> ModelSelection { try await call("GET", "/agents/model-selection") }
    /// `key` is `mode`, `small`, `medium` or `large`.
    public func setModelSelection(_ key: String, _ value: String?) async throws -> ModelSelection {
        try await call("PATCH", "/agents/model-selection", body: .object([key: nullable(value)]))
    }

    public func saveDocument(_ field: DocumentField, _ content: String, reason: String? = nil) async throws {
        var body: [String: JSONValue] = ["content": .string(content)]
        if let reason, !reason.isEmpty { body["reason"] = .string(reason) }
        try await run("PATCH", "/agents/documents/\(field.rawValue)", body: .object(body))
    }
    public func history(_ field: DocumentField) async throws -> DocumentHistory { try await call("GET", "/agents/documents/\(field.rawValue)/revisions") }
    public func revision(_ field: DocumentField, _ id: String) async throws -> DocumentRevision {
        try await call("GET", "/agents/documents/\(field.rawValue)/revisions/\(pathPart(id))")
    }
    /// Answers 409 when the document changed since the newest revision was `expected`.
    public func restore(_ field: DocumentField, _ id: String, expected: String) async throws {
        try await run("POST", "/agents/documents/\(field.rawValue)/revisions/\(pathPart(id))/restore", body: ["expectedRevisionId": .string(expected)])
    }

    public func heartbeat() async throws -> HeartbeatStatus { try await call("GET", "/agents/heartbeat/status") }
    public func startHeartbeat(_ agent: AgentDetails) async throws { try await run("POST", "/agents/heartbeat/start", body: ["agent": agent.json]) }
    public func stopHeartbeat() async throws { try await run("POST", "/agents/heartbeat/stop", body: [:]) }
    /// The runtime answers when the heartbeat ends.
    public func triggerHeartbeat() async throws { _ = try await data("POST", "/agents/heartbeat/trigger", body: Data("{}".utf8), timeout: 24 * 3600) }
    public func setHeartbeatInterval(ms: Int) async throws -> HeartbeatStatus {
        try await call("PATCH", "/agents/heartbeat/interval", body: ["intervalMs": .number(Double(ms))])
    }
    public func heartbeatDelivery() async throws -> HeartbeatDelivery { try await call("GET", "/agents/heartbeat/delivery") }
    public func setHeartbeatDelivery(_ delivery: HeartbeatDelivery) async throws -> HeartbeatDelivery {
        try await call("PATCH", "/agents/heartbeat/delivery", body: delivery.json)
    }

    public func telemetryNotice() async throws -> Bool {
        let answer: JSONValue = try await call("GET", "/agents/telemetry/notice")
        return answer["show"]?.bool ?? false
    }
    public func markTelemetryNoticeSeen() async throws { try await run("POST", "/agents/telemetry/notice/seen", body: [:]) }

    /// Saves the agent's backup at `target`. What is there stays until the whole backup is on disk.
    @concurrent
    public func saveBackup(to target: URL) async throws {
        let (file, response) = try await session.download(from: url("/agents/export"))
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw Self.error(status: status, data: (try? Data(contentsOf: file)) ?? Data()) }
        let part = target.deletingLastPathComponent().appending(path: ".\(target.lastPathComponent).part")
        try? FileManager.default.removeItem(at: part)
        try FileManager.default.moveItem(at: file, to: part)
        _ = try FileManager.default.replaceItemAt(target, withItemAt: part)
    }
    public func restoreBackup(_ file: Data, name: String) async throws {
        let _: JSONValue = try await upload("/agents/import", file: file, name: name, type: "application/gzip")
    }

    public func updateStatus() async throws -> RuntimeUpdate { try await call("GET", "/agents/update/status") }
    /// Looks for a release and installs it. Gives the version that it installs, or throws the reason that there is none.
    @discardableResult
    public func applyUpdate() async throws -> String {
        let answer: JSONValue = try await call("POST", "/agents/update", body: [:])
        return answer["version"]?.string ?? "the latest version"
    }

    public func codingAgents() async throws -> [CodingAgent] {
        struct Answer: Decodable, Sendable { let agents: Lenient<CodingAgent> }
        let answer: Answer = try await call("GET", "/agents/coding-agents")
        return answer.agents.elements
    }
    public func codingAgentUsage() async throws -> [CodingAgentUsage] {
        struct Answer: Decodable, Sendable { let agents: Lenient<CodingAgentUsage> }
        let answer: Answer = try await call("GET", "/agents/coding-agents/usage")
        return answer.agents.elements
    }
    public func startSignIn(_ agent: String) async throws -> SignInAttempt { try await call("POST", "/agents/coding-agents/\(pathPart(agent))/sign-in", body: [:]) }
    public func signIn(_ agent: String, _ id: String) async throws -> SignInAttempt { try await call("GET", "/agents/coding-agents/\(pathPart(agent))/sign-in/\(pathPart(id))") }
    public func sendSignInCode(_ agent: String, _ id: String, code: String) async throws -> SignInAttempt {
        try await call("POST", "/agents/coding-agents/\(pathPart(agent))/sign-in/\(pathPart(id))/code", body: ["code": .string(code)])
    }
    public func signOut(_ agent: String) async throws -> CodingAgent { try await call("POST", "/agents/coding-agents/\(pathPart(agent))/sign-out", body: [:]) }

    public func chatGPTStatus() async throws -> ChatGPTSignIn { try await call("GET", "/agents/chatgpt-auth/status") }
    public func startChatGPTSignIn() async throws -> URL? {
        let answer: JSONValue = try await call("POST", "/agents/chatgpt-auth/start", body: [:])
        return answer["authorizeUrl"]?.string.flatMap(URL.init(string:))
    }
    public func completeChatGPTSignIn(callback: String) async throws -> ChatGPTSignIn {
        try await call("POST", "/agents/chatgpt-auth/complete", body: ["callbackUrl": .string(callback)])
    }
    public func signOutChatGPT() async throws -> ChatGPTSignIn { try await call("POST", "/agents/chatgpt-auth/sign-out", body: [:]) }
}

// MARK: Tasks, webhooks and channels

extension RuntimeClient {
    public func tasks() async throws -> [ScheduledTask] {
        let answer: Lenient<ScheduledTask> = try await call("GET", "/agents/cron-tasks")
        return answer.elements
    }
    public func createTask(_ input: ScheduledTaskInput) async throws -> ScheduledTask { try await call("POST", "/agents/cron-tasks", body: input.json) }
    public func updateTask(_ id: String, _ changes: JSONValue) async throws -> ScheduledTask { try await call("PATCH", "/agents/cron-tasks/\(pathPart(id))", body: changes) }
    public func deleteTask(_ id: String) async throws { try await run("DELETE", "/agents/cron-tasks/\(pathPart(id))") }

    public func webhookReceiver() async throws -> WebhookReceiver { try await call("GET", "/agents/webhooks/receiver") }
    public func setWebhookReceiver(_ on: Bool) async throws { try await run("PATCH", "/agents/webhooks/receiver", body: ["enabled": .bool(on)]) }
    public func webhooks() async throws -> [WebhookSubscription] {
        let answer: Lenient<WebhookSubscription> = try await call("GET", "/agents/webhook-subscriptions")
        return answer.elements
    }
    public func createWebhook(_ body: JSONValue) async throws -> WebhookSubscription { try await call("POST", "/agents/webhook-subscriptions", body: body) }
    public func updateWebhook(_ id: String, _ body: JSONValue) async throws -> WebhookSubscription { try await call("PATCH", "/agents/webhook-subscriptions/\(pathPart(id))", body: body) }
    public func deleteWebhook(_ id: String) async throws { try await run("DELETE", "/agents/webhook-subscriptions/\(pathPart(id))") }

    /// `platform` is `slack` or `teams`.
    public func workspaces(_ platform: String) async throws -> [ChannelWorkspace] {
        struct Answer: Decodable, Sendable { let workspaces: Lenient<ChannelWorkspace> }
        let answer: Answer = try await call("GET", "/agents/\(platform)/workspaces")
        return answer.workspaces.elements
    }
    public func link(_ platform: String) async throws -> ChannelLink { try await call("GET", "/agents/\(platform)-link-status") }
    public func channels(_ platform: String) async throws -> [ChannelMapping] {
        struct Answer: Decodable, Sendable { let channels: Lenient<ChannelMapping> }
        let answer: Answer = try await call("GET", "/agents/\(platform)-channel-mappings")
        return answer.channels.elements
    }
    /// What a code links: the person's direct message, or a channel.
    public enum LinkKind: String, Sendable { case directMessage = "DM", channel = "CHANNEL" }
    public func verificationCode(_ platform: String, _ kind: LinkKind, connection: String, agent: AgentSummary) async throws -> String {
        let answer: JSONValue = try await call(
            "POST", "/agents/\(platform)/create-verification-code",
            body: [
                "type": .string(kind.rawValue), "lensUserId": .string(agent.userId), "connectionId": .string(connection),
                "agentId": .string(agent.agentId), "agentName": .string(agent.name),
                "expiresAt": .string(Wire.text(from: Date().addingTimeInterval(900))),
            ])
        return answer["code"]?.string ?? ""
    }
    public func unlinkDM(_ platform: String) async throws { try await run("DELETE", "/agents/\(platform)/dm-mapping") }
    public func unlinkChannel(_ platform: String, _ id: String) async throws { try await run("DELETE", "/agents/\(platform)/channel-mapping/\(pathPart(id))") }
    public func setMainChannel(_ platform: String, _ id: String) async throws { try await run("PUT", "/agents/\(platform)/channel-mapping/\(pathPart(id))/main", body: [:]) }

    public func heartbeatTriggers(user: String) async throws -> [HeartbeatTrigger] {
        let answer: Lenient<HeartbeatTrigger> = try await call("GET", "/agents/slack-heartbeat-trigger", query: ["userId": user])
        return answer.elements
    }
    public func createHeartbeatTrigger(connection: String, channel: String, name: String?, user: String, throttle: Int, includeApps: Bool) async throws {
        try await run("POST", "/agents/slack-heartbeat-trigger",
                      body: ["connectionId": .string(connection), "channelId": .string(channel), "channelName": nullable(name),
                             "userId": .string(user), "throttleSeconds": .number(Double(throttle)), "includeAppMessages": .bool(includeApps)])
    }
    public func updateHeartbeatTrigger(_ id: String, user: String, throttle: Int, includeApps: Bool) async throws {
        try await run("PATCH", "/agents/slack-heartbeat-trigger",
                      body: ["triggerId": .string(id), "userId": .string(user), "throttleSeconds": .number(Double(throttle)), "includeAppMessages": .bool(includeApps)])
    }
    public func deleteHeartbeatTrigger(_ id: String, user: String) async throws {
        try await run("DELETE", "/agents/slack-heartbeat-trigger/\(pathPart(id))", query: ["userId": user])
    }
}

// MARK: Skills, plugins and extensions

extension RuntimeClient {
    public func skills(thread: String? = nil) async throws -> [Skill] {
        let answer: Lenient<Skill> = try await call("GET", "/agents/skills", query: ["threadId": thread])
        return answer.elements
    }
    public func runSkill(_ name: String, thread: String?) async throws {
        try await run("POST", "/agents/skills/\(pathPart(name))/run", body: thread.map { ["threadId": .string($0)] } ?? [:])
    }
    public func plugins() async throws -> [Plugin] {
        let answer: Lenient<Plugin> = try await call("GET", "/agents/plugins")
        return answer.elements
    }

    public func extensions() async throws -> [Extension] {
        let answer: Lenient<Extension> = try await call("GET", "/agents/extensions")
        return answer.elements
    }
    public func installExtension(_ file: Data) async throws -> Extension {
        try Wire.decoder().decode(Extension.self, from: await data("POST", "/agents/extensions", body: file, contentType: "application/wasm"))
    }
    /// Answers 409 when the extension declares other access than the person saw.
    public func enableExtension(_ id: String, access: String) async throws -> Extension {
        try await call("POST", "/agents/extensions/\(pathPart(id))/enable", body: ["access": .string(access)])
    }
    public func disableExtension(_ id: String) async throws -> Extension { try await call("POST", "/agents/extensions/\(pathPart(id))/disable", body: [:]) }
    public func uninstallExtension(_ id: String) async throws { try await run("DELETE", "/agents/extensions/\(pathPart(id))") }
    public func extensionCommands() async throws -> [ExtensionCommand] {
        let answer: Lenient<ExtensionCommand> = try await call("GET", "/agents/extensions/commands")
        return answer.elements
    }
    public func runExtensionCommand(_ name: String, arguments: String, thread: String?) async throws -> ExtensionCommandResult {
        var body: [String: JSONValue] = ["arguments": .string(arguments)]
        if let thread { body["threadId"] = .string(thread) }
        return try await call("POST", "/agents/extensions/commands/\(pathPart(name))/run", body: .object(body))
    }
    public func extensionPage(_ id: String, _ page: String) async throws -> GeneratedUI {
        let answer: UIAnswer = try await call("GET", "/agents/extensions/\(pathPart(id))/pages/\(pathPart(page))")
        return answer.ui
    }
    public func pressExtensionPage(_ id: String, _ page: String, element: String) async throws {
        try await run("POST", "/agents/extensions/\(pathPart(id))/pages/\(pathPart(page))/press", body: ["elementId": .string(element)])
    }
}

// MARK: Activity and spending

extension RuntimeClient {
    public func usage(hours: Int) async throws -> Usage { try await call("GET", "/agents/activity/llm-usage", query: ["hours": String(hours)]) }
    public func toolCalls(cursor: String? = nil, limit: Int = 50) async throws -> Page<ToolCallEntry> {
        try await call("GET", "/agents/activity/tool-calls", query: ["limit": String(limit), "cursor": cursor])
    }
    public func webhookRuns(cursor: String? = nil, limit: Int = 50) async throws -> Page<WebhookRun> {
        try await call("GET", "/agents/activity/webhook-runs", query: ["limit": String(limit), "cursor": cursor])
    }
    public func webhookRun(_ id: String) async throws -> WebhookRun { try await call("GET", "/agents/activity/webhook-runs/\(pathPart(id))") }

    private func range(_ from: Date, _ to: Date) -> [String: String?] { ["from": Wire.text(from: from), "to": Wire.text(from: to)] }
    public func spending(from: Date, to: Date) async throws -> SpendSummary { try await call("GET", "/agents/spending", query: range(from, to)) }
    public func spendingPeriods(_ period: String, count: Int) async throws -> SpendPeriods {
        try await call("GET", "/agents/spending/periods", query: ["period": period, "count": String(count)])
    }
    public func spendingThreads(from: Date, to: Date, offset: Int = 0, limit: Int = 25) async throws -> ThreadSpendPage {
        try await call("GET", "/agents/spending/threads", query: range(from, to).merging(["limit": String(limit), "offset": String(offset)]) { $1 })
    }
    public func spendingThread(_ id: String) async throws -> ThreadSpendDetail { try await call("GET", "/agents/spending/threads/\(pathPart(id))") }
    public func spendingRequest(_ id: String) async throws -> RequestSpendDetail { try await call("GET", "/agents/spending/requests/\(pathPart(id))") }
    public func spendingSources(_ category: String, from: Date, to: Date) async throws -> [SourceSpend] {
        struct Answer: Decodable, Sendable { let sources: [SourceSpend] }
        let answer: Answer = try await call("GET", "/agents/spending/sources", query: range(from, to).merging(["category": category]) { $1 })
        return answer.sources
    }

    public func computers() async throws -> [ComputerSummary] {
        let answer: JSONValue = try await call("GET", "/agents/computers")
        let list = answer["computers"] ?? answer
        return (try? list.decoded(as: Lenient<ComputerSummary>.self).elements) ?? []
    }
}

// MARK: Computers

extension RuntimeClient {
    public func computer(_ id: String) async throws -> ComputerStatus { try await call("GET", "/agents/computers/\(pathPart(id))") }
    /// `action` is `control`, `continue` or `stop`.
    public func computer(_ id: String, _ action: String, body: JSONValue = [:]) async throws {
        try await run("POST", "/agents/computers/\(pathPart(id))/\(action)", body: body)
    }
    /// Ends a request for help. The route is the same for every computer.
    public func answerHelp(_ id: String, action: String, client: String? = nil) async throws {
        var body: [String: JSONValue] = ["action": .string(action)]
        if let client { body["clientId"] = .string(client) }
        try await run("POST", "/agents/computer/help/\(pathPart(id))", body: .object(body))
    }
    public func signIn(help id: String, user: String, password: String) async throws {
        try await run("POST", "/agents/computer/help/\(pathPart(id))/credentials", body: ["username": .string(user), "password": .string(password)])
    }
    public func renameComputer(_ id: String, _ name: String) async throws { try await run("PATCH", "/agents/computers/\(pathPart(id))", body: ["name": .string(name)]) }
    public func removeComputer(_ id: String) async throws { try await run("DELETE", "/agents/computers/\(pathPart(id))") }
}
