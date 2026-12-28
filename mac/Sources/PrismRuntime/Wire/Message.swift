import Foundation

public enum MessageRole: String, Codable, Sendable { case user = "USER", agent = "AGENT", system = "SYSTEM" }

public enum MessageTrigger: Codable, Sendable, Hashable {
    case userInput, heartbeat, cronTask, goal, webhook, agentMessage
    case other(String)

    private static let names: [(String, MessageTrigger)] = [
        ("USER_INPUT", .userInput), ("HEARTBEAT", .heartbeat), ("CRON_TASK", .cronTask), ("GOAL", .goal),
        ("WEBHOOK", .webhook), ("AGENT_MESSAGE", .agentMessage),
    ]

    public init(from decoder: Decoder) throws {
        let name = try decoder.singleValueContainer().decode(String.self)
        self = Self.names.first { $0.0 == name }?.1 ?? .other(name)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        if case .other(let name) = self { return try container.encode(name) }
        try container.encode(Self.names.first { $0.1 == self }!.0)
    }
}

public struct ToolCall: Codable, Sendable, Hashable {
    public struct Truncation: Codable, Sendable, Hashable {
        public let totalChars: Int
        public let keptChars: Int
        public let omittedChars: Int
    }

    public let tool: String
    public let input: String
    /// The result as the model received it.
    public let output: String
    public let success: Bool
    public let truncated: Truncation?

    public init(tool: String, input: String, output: String, success: Bool, truncated: Truncation? = nil) {
        self.tool = tool
        self.input = input
        self.output = output
        self.success = success
        self.truncated = truncated
    }
}

public struct Attachment: Codable, Sendable, Hashable, Identifiable {
    public enum Category: String, Codable, Sendable { case image, pdf, text, unreadable }

    public let id: String
    public let filename: String
    public let mediaType: String
    public let sizeBytes: Int
    public let category: Category
    /// The content is past its retention, and only this description is left.
    public let expired: Bool?
    /// The message's text shows this image at its place.
    public let inline: Bool?

    public init(id: String, filename: String, mediaType: String, sizeBytes: Int, category: Category, expired: Bool? = nil,
                inline: Bool? = nil) {
        self.id = id
        self.filename = filename
        self.mediaType = mediaType
        self.sizeBytes = sizeBytes
        self.category = category
        self.expired = expired
        self.inline = inline
    }

    public var isVideo: Bool { mediaType.hasPrefix("video/") }
}

public struct Message: Codable, Sendable, Hashable, Identifiable {
    public enum AgentMessageKind: String, Codable, Sendable { case message, ask, notice }

    public var id: String
    public var threadId: String
    public var role: MessageRole
    public var content: String
    public var triggeredBy: MessageTrigger
    public var toolCalls: [ToolCall]?
    public var blocks: [JSONValue]?
    public var isCompacted: Bool?
    /// Text that a verbose turn delivers before its reply.
    public var step: Bool?
    public var createdAt: Date
    public var attachments: [Attachment]?
    public var senderId: String?
    public var senderName: String?
    public var agentMessageKind: AgentMessageKind?

    public init(id: String, threadId: String, role: MessageRole, content: String, triggeredBy: MessageTrigger = .userInput,
                toolCalls: [ToolCall]? = nil, blocks: [JSONValue]? = nil, step: Bool? = nil, createdAt: Date = Date(),
                attachments: [Attachment]? = nil, senderId: String? = nil, senderName: String? = nil) {
        self.id = id
        self.threadId = threadId
        self.role = role
        self.content = content
        self.triggeredBy = triggeredBy
        self.toolCalls = toolCalls
        self.blocks = blocks
        self.step = step
        self.createdAt = createdAt
        self.attachments = attachments
        self.senderId = senderId
        self.senderName = senderName
    }

    /// The order every client keeps: oldest first, a tie broken by id.
    public static func isInOrder(_ a: Message, _ b: Message) -> Bool {
        a.createdAt == b.createdAt ? a.id < b.id : a.createdAt < b.createdAt
    }

    public func blocks<T: Decodable>(_ type: String, as kind: T.Type) -> [T] {
        (blocks ?? []).compactMap { $0["type"]?.string == type ? try? $0.decoded(as: kind) : nil }
    }

    public var questionCard: QuestionCard? { blocks("question_card", as: QuestionCard.self).first }
    public var generatedUI: GeneratedUI? { blocks("generated_ui", as: GeneratedUI.self).first }
    public var signInRequests: [CodingAgentSignInRequest] { blocks("coding_agent_sign_in", as: CodingAgentSignInRequest.self) }
    public var computerHelp: [ComputerHelp] { blocks("computer_help", as: ComputerHelp.self) }
    public var reasoning: [String] {
        (blocks ?? []).compactMap { block in
            guard block["type"]?.string == "reasoning", let text = block["text"]?.string,
                !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { return nil }
            return text
        }
    }
}

public struct ContextUsage: Codable, Sendable, Hashable {
    public let threadId: String
    public let modelId: String
    public let usedTokens: Int
    public let windowTokens: Int
    public let usedPercent: Int
}

public struct ConversationThread: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let agentId: String?
    public let userId: String?
    public var title: String?
    public var titleIsPlaceholder: Bool?
    public let threadSource: String?
    public let workspaceRoot: String?
    public let createdAt: Date
    public var updatedAt: Date
    public var messages: [Message]?

    public init(id: String, title: String?, titleIsPlaceholder: Bool? = nil, workspaceRoot: String? = nil, createdAt: Date,
                updatedAt: Date? = nil) {
        self.id = id
        self.title = title
        self.titleIsPlaceholder = titleIsPlaceholder
        self.workspaceRoot = workspaceRoot
        self.createdAt = createdAt
        self.updatedAt = updatedAt ?? createdAt
        agentId = nil
        userId = nil
        threadSource = nil
    }
}
