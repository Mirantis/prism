import Foundation

public struct Usage: Codable, Sendable, Hashable {
    public struct Model: Codable, Sendable, Hashable, Identifiable {
        public let model: String
        public let calls: Int
        public let totalTokens: Int
        public let inputTokens: Int
        public let outputTokens: Int
        public var id: String { model }
    }
    public let windowHours: Int
    public let totalTokens: Int
    public let inputTokens: Int
    public let outputTokens: Int
    public let cacheReadTokens: Int
    public let cacheHitPercent: Double?
    public let calls: Int
    public let byModel: [Model]
}

public struct Page<Item: Codable & Sendable & Hashable>: Codable, Sendable, Hashable {
    public let items: [Item]
    public let nextCursor: String?
}

public struct ToolCallEntry: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let timestamp: Date
    public let threadId: String
    public let threadTitle: String?
    public let triggeredBy: MessageTrigger
    public let tool: String
    public let input: String
    public let output: String
    public let success: Bool
    public let truncated: ToolCall.Truncation?
    public var call: ToolCall { ToolCall(tool: tool, input: input, output: output, success: success, truncated: truncated) }
}

public struct WebhookRun: Codable, Sendable, Hashable, Identifiable {
    public struct Delivered: Codable, Sendable, Hashable { public let content: String; public let toolCalls: [ToolCall] }
    public struct Posted: Codable, Sendable, Hashable {
        public let id: String
        public let threadId: String
        public let threadTitle: String?
        public let inWebChat: Bool
    }
    public let id: String
    public let name: String
    public let event: String
    public let status: String
    public let error: String?
    public let createdAt: Date
    public let finishedAt: Date?
    public let message: Posted?
    public let coalescedInto: String?
    public let delivered: Delivered?
}

public struct SpendEntry: Codable, Sendable, Hashable, Identifiable {
    public let costUsd: Double
    public let calls: Int
    public let unpricedCalls: Int
    public let inputTokens: Int
    public let outputTokens: Int
    public let cacheReadTokens: Int
    public let cacheWriteTokens: Int
    public let kind: String?
    public let category: String?
    public let model: String?
    public let purpose: String?
    public var id: String { kind ?? category ?? model ?? purpose ?? "" }
}

public struct SpendSummary: Codable, Sendable, Hashable {
    public let costUsd: Double
    public let calls: Int
    public let unpricedCalls: Int
    public let inputTokens: Int
    public let outputTokens: Int
    public let cacheReadTokens: Int
    public let cacheWriteTokens: Int
    public let byKind: [SpendEntry]
    public let byCategory: [SpendEntry]
    public let byModel: [SpendEntry]
    public let byPurpose: [SpendEntry]
}

public struct SpendPeriods: Codable, Sendable, Hashable {
    public struct Period: Codable, Sendable, Hashable, Identifiable {
        public let start: String
        public let from: Date
        public let to: Date
        public let costUsd: Double
        public let calls: Int
        public let unpricedCalls: Int
        public let costUsdByKind: [String: Double]
        public var id: String { start }
    }
    public let period: String
    public let timezone: String
    public let periods: [Period]
}

public struct ThreadSpend: Codable, Sendable, Hashable, Identifiable {
    public let threadId: String
    public let title: String?
    public let costUsd: Double
    public let calls: Int
    public let requests: Int
    public let lastCallAt: Date
    public var id: String { threadId }
}

public struct ThreadSpendPage: Codable, Sendable, Hashable {
    public let threads: [ThreadSpend]
    public let nextOffset: Int?
}

public struct ThreadSpendDetail: Codable, Sendable, Hashable {
    public struct Request: Codable, Sendable, Hashable, Identifiable {
        public let requestId: String
        public let kind: String
        public let preview: String?
        public let costUsd: Double
        public let calls: Int
        public let firstCallAt: Date
        public var id: String { requestId }
    }
    public let threadId: String
    public let title: String?
    public let opensInChat: Bool
    public let costUsd: Double
    public let calls: Int
    public let byModel: [SpendEntry]
    public let byPurpose: [SpendEntry]
    public let requests: [Request]
    /// The calls that belong to no request.
    public let unattributed: SpendEntry?
}

/// What one request cost, for each purpose and model.
public struct RequestSpendDetail: Codable, Sendable, Hashable {
    public let requestId: String
    public let costUsd: Double
    public let unpricedCalls: Int
    public let byModel: [SpendEntry]
    public let byPurpose: [SpendEntry]
}

public struct SourceSpend: Codable, Sendable, Hashable, Identifiable {
    public let sourceId: String?
    public let name: String?
    public let costUsd: Double
    public let calls: Int
    public var id: String { sourceId ?? name ?? "" }
}
