import Foundation

public struct AgentSummary: Codable, Sendable, Hashable {
    public let agentId: String
    public let userId: String
    public var name: String
    public let hasComputer: Bool?
    public let threadMode: ThreadMode?
}

public enum DocumentField: String, Codable, Sendable, CaseIterable, Identifiable {
    case agentMd, soulMd, userMd, heartbeatMd, memoryMd, visionMd, bootstrapMd
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .agentMd: "Agent Guide"
        case .soulMd: "Soul"
        case .userMd: "User"
        case .heartbeatMd: "Heartbeat"
        case .memoryMd: "Memory"
        case .visionMd: "Vision"
        case .bootstrapMd: "Bootstrap"
        }
    }
}

public struct AgentDetails: Codable, Sendable, Hashable {
    public let id: String
    public let userId: String
    public var name: String
    public let agentType: String?
    public var soulMd: String?
    public var userMd: String?
    public var memoryMd: String?
    public var heartbeatMd: String?
    public var visionMd: String?
    public var agentMd: String?
    public var bootstrapMd: String?
    public let model: String?
    public let heartbeatModel: String?
    public let cronModel: String?
    public var verbose: Bool
    public var lockedIn: Bool
    public let timezone: String?
    public let status: String?
    public let lastHeartbeat: Date?
    public let heartbeatIntervalMs: Int?
    public let createdAt: Date
    public let updatedAt: Date

    public func text(of field: DocumentField) -> String {
        let value = switch field {
        case .agentMd: agentMd
        case .soulMd: soulMd
        case .userMd: userMd
        case .heartbeatMd: heartbeatMd
        case .memoryMd: memoryMd
        case .visionMd: visionMd
        case .bootstrapMd: bootstrapMd
        }
        return value ?? ""
    }
}

public struct DocumentRevision: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let actor: String
    public let method: String
    public let reason: String
    public let matchesCurrent: Bool?
    public let createdAt: Date
    public let content: String?
}

public struct DocumentHistory: Codable, Sendable, Hashable {
    public let field: String
    public let bound: Int
    public let drifted: Bool
    public let revisions: [DocumentRevision]
}

public struct ModelInfo: Codable, Sendable, Hashable { public let model: String }

public struct ProviderStatus: Codable, Sendable, Hashable {
    public let provider: String
    public let missingSettings: [String]
}

public struct ModelOverride: Codable, Sendable, Hashable {
    public let model: String?
    public let effective: String
}

public struct ModelSelection: Codable, Sendable, Hashable {
    public struct Choice: Codable, Sendable, Hashable {
        public let override: String?
        public let effective: String?
    }
    public let mode: Choice
    public let tiers: [String: Choice]
}

public struct HeartbeatStatus: Codable, Sendable, Hashable {
    public let isActive: Bool
    public let lastRun: Date?
    public let isRunning: Bool
    public let consecutiveErrors: Int
    public let nextRun: Date?
    public let intervalMs: Int?
}

public enum DeliverTo: String, Codable, Sendable, CaseIterable, Identifiable {
    case all, chat, slack, teams, none
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .all: "Everywhere"
        case .chat: "Chat only"
        case .slack: "Slack"
        case .teams: "Teams"
        case .none: "Nowhere"
        }
    }
}

public struct HeartbeatDelivery: Codable, Sendable, Hashable {
    public var deliverTo: DeliverTo
    public var channelIds: [String]
    public init(deliverTo: DeliverTo, channelIds: [String]) { (self.deliverTo, self.channelIds) = (deliverTo, channelIds) }
}

public struct ChannelLink: Codable, Sendable, Hashable {
    public let hasDmMapping: Bool
    public let hasChannelMapping: Bool
    public let slackUserId: String?
}

/// A linked Slack channel or Teams conversation.
public struct ChannelMapping: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let channelId: String?
    public let conversationId: String?
    public let channelName: String?
    public let agentName: String
    public let linkedAt: Date
    public let isMain: Bool
    public var target: String { channelId ?? conversationId ?? id }
}

public struct ChannelWorkspace: Codable, Sendable, Hashable {
    public let teamId: String?
    public let teamName: String?
    public let tenantId: String?
    public let name: String?
    public var connectionId: String { teamId ?? tenantId ?? "" }
    public var title: String { teamName ?? name ?? connectionId }
}

public struct HeartbeatTrigger: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let slackChannelId: String
    public let slackChannelName: String?
    public let isActive: Bool
    public let throttleSeconds: Int
    public let includeAppMessages: Bool?
    public let lastTriggeredAt: Date?
}

public struct Workflow: Codable, Sendable, Hashable {
    public struct Step: Codable, Sendable, Hashable, Identifiable {
        public let id: String
        public let name: String
        public let next: [String]
        public let kind: String
        public let code: String?
        public let prompt: String?
        public let outputSchema: JSONValue?
    }
    public let start: String
    public let steps: [Step]
}

public struct EventCheck: Codable, Sendable, Hashable {
    public let kind: String
    public let command: String?
    public let server: String?
    public let tool: String?
    public let arguments: JSONValue?
    public let jq: String?
}

public struct ScheduledTask: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public var name: String
    public var schedule: String
    public let recurring: Bool
    public var instruction: String?
    public var isActive: Bool
    public let lastRunAt: Date?
    public let nextRunAt: Date?
    public let threadId: String?
    public var deliverTo: DeliverTo
    public var channelIds: [String]
    public let trigger: String
    public let check: EventCheck?
    public let checkIntervalMinutes: Int?
    public let lastCheckAt: Date?
    public let failedChecks: Int
    public let workflow: Workflow
    public let hasWorkflow: Bool
    public var isEvent: Bool { trigger == "event" }
}

public struct ScheduledTaskInput: Codable, Sendable, Hashable {
    public var name: String
    public var schedule: String
    public var instruction: String
    public var deliverTo: DeliverTo
    public var channelIds: [String]
    public init(name: String = "", schedule: String = "0 9 * * *", instruction: String = "", deliverTo: DeliverTo = .all,
                channelIds: [String] = []) {
        self.name = name
        self.schedule = schedule
        self.instruction = instruction
        self.deliverTo = deliverTo
        self.channelIds = channelIds
    }
}

public struct WebhookReceiver: Codable, Sendable, Hashable {
    public let enabled: Bool
    public let port: Int
    public let publicUrl: String?
}

public struct WebhookSubscription: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let name: String
    public let description: String?
    public let events: String?
    public let prompt: String?
    public let deliverTo: DeliverTo
    public let slackChannelIds: [String]
    public let deliverOnly: Bool
    public let isActive: Bool
    public let coalesceSeconds: Int?
    public let authType: String
    public let authHeader: String?
    public let authPrefix: String?
    public let authAlgorithm: String
    public let authEncoding: String
    public let authSignedUrl: String?
    public let hasSecret: Bool
}

public struct Skill: Codable, Sendable, Hashable, Identifiable {
    public let name: String
    public let description: String
    public let source: String
    public let pluginId: String?
    public var id: String { source + "/" + name }
}

public struct Plugin: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let name: String
    public let displayName: String?
    public let version: String?
    public let description: String?
    public let skills: [String]
    public let mcpServers: [String]
    public let hooks: [String]?
    public let diagnostics: [String]
}

public struct Extension: Codable, Sendable, Hashable, Identifiable {
    public struct Variable: Codable, Sendable, Hashable { public let name: String; public let set: Bool }
    public struct Provider: Codable, Sendable, Hashable { public let name: String; public let models: [String]; public let selected: Bool }
    public struct Command: Codable, Sendable, Hashable { public let name: String; public let description: String; public let argumentHint: String? }
    public struct Tool: Codable, Sendable, Hashable { public let name: String; public let description: String }
    public struct Trigger: Codable, Sendable, Hashable {
        public let name: String
        public let description: String
        public let intervalSeconds: Int?
        public let webhookPath: String?
    }
    public struct Page: Codable, Sendable, Hashable { public let name: String; public let title: String; public let refreshSeconds: Double? }

    public let id: String
    public let name: String
    public let version: String
    public let author: String
    public let license: String
    public let source: String?
    public let description: String?
    public let interfaceVersion: String
    public let hosts: [String]
    public let env: [Variable]
    public let access: String
    public let enabled: Bool
    public let development: Bool
    public let status: String
    public let error: String?
    public let commands: [Command]
    public let llmProviders: [Provider]
    public let embeddingProviders: [Provider]
    public let realtimeProviders: [Provider]
    public let tools: [Tool]
    public let triggers: [Trigger]
    public let pages: [Page]
    public let model: Bool
    public let toolPolicy: Bool
    public let resultFilter: Bool
    public let worker: Bool
    public let hooks: [String]
    public let prompt: String?
}

public struct ExtensionCommand: Codable, Sendable, Hashable, Identifiable {
    public let name: String
    public let description: String
    public let argumentHint: String?
    public let extensionId: String
    public var id: String { name }
}

public struct ExtensionCommandResult: Codable, Sendable, Hashable {
    /// `reply`, with a text to show, or `prompt`, with the conversation of the turn it started.
    public let kind: String
    public let text: String?
    public let threadId: String?
}

public struct Goal: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let threadId: String
    public let objective: String
    public let status: String
    public let tokenBudget: Int?
    public let tokensUsed: Int
    public let turnCount: Int
    public let maxTurns: Int
    public let lastReason: String?
    public let createdAt: Date
    public let completedAt: Date?
}

public struct ContextBreakdown: Codable, Sendable, Hashable {
    public struct Category: Codable, Sendable, Hashable, Identifiable {
        public let id: String
        public let label: String
        public let tokens: Int
    }
    public let modelId: String
    public let windowTokens: Int?
    public let usedTokens: Int
    public let measured: Bool
    public let categories: [Category]
    public let freeTokens: Int?
    public let compactionThresholdPercent: Int?
    public let mcpTools: Int
    public let deferredTools: Int
    public let skills: Int
}

public struct RuntimeUpdate: Codable, Sendable, Hashable {
    public struct Attempt: Codable, Sendable, Hashable {
        public let versionTo: String
        public let outcome: String
        public let errorCode: String?
    }
    public let enabled: Bool
    public let reason: String?
    public let currentVersion: String
    public let latestVersion: String?
    public let updateAvailable: Bool
    public let applying: Bool
    public let lastAttempt: Attempt?
}

public struct SignInAttempt: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let agent: String
    /// `waiting`, `checking`, `signed_in`, `failed` or `expired`.
    public let status: String
    public let url: String?
    public let userCode: String?
    public let error: String?
}

public struct CodingAgent: Codable, Sendable, Hashable, Identifiable {
    public struct Account: Codable, Sendable, Hashable { public let plan: String; public let email: String }
    public let agent: String
    public let name: String
    public let available: Bool
    public let subscription: Bool
    public let forced: Bool
    public let account: Account?
    public let attempt: SignInAttempt?
    public var id: String { agent }
}

public struct CodingAgentUsage: Codable, Sendable, Hashable {
    public let agent: String
    public let usedPercent: Int
}

public struct ChatGPTSignIn: Codable, Sendable, Hashable {
    public let enabled: Bool
    public let signedIn: Bool
    public let email: String?
    public let signInPending: Bool
}

public struct ComputerSummary: Codable, Sendable, Hashable, Identifiable {
    public static let localID = "local"
    public struct Size: Codable, Sendable, Hashable { public let width: Int; public let height: Int }
    public struct Problem: Codable, Sendable, Hashable { public let capability: String; public let message: String }
    public struct Owner: Codable, Sendable, Hashable { public let threadId: String?; public let mode: String }
    public let id: String
    public let kind: String
    public let name: String
    public let connection: String
    public let platform: String?
    public let clientVersion: String?
    public let display: Size?
    public let capabilities: [String]
    public let problems: [Problem]
    public let lastConnectedAt: Date?
    public let lastSeenAt: Date?
    public let owner: Owner?
    public let controller: String?
    public var isConnected: Bool { connection == "connected" }
}

public struct ComputerStatus: Codable, Sendable, Hashable {
    public struct Owner: Codable, Sendable, Hashable { public let id: String; public let threadId: String?; public let mode: String }
    public let computerId: String?
    public let connection: String?
    public let screen: Bool?
    public let available: Bool?
    public let running: Bool?
    public let starting: Bool?
    public let paused: Bool?
    public let secure: Bool?
    public let controller: String?
    public let owner: Owner?
    public let waiting: [Owner]?
    public let help: [ComputerHelp]?
    public let computers: [ComputerSummary]?
}
