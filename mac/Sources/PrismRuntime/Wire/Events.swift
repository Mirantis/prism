import Foundation

public enum TurnState: String, Codable, Sendable { case queued, running, idle }

public struct TurnStep: Codable, Sendable, Hashable {
    public let index: Int
    public let tool: String
}

public struct TurnEvent: Codable, Sendable, Hashable {
    public enum Outcome: String, Codable, Sendable { case completed, cancelled, failed }
    public let threadId: String
    public let state: TurnState
    public let outcome: Outcome?
    public let error: String?
    public let step: TurnStep?
}

public struct ThreadEvent: Codable, Sendable, Hashable {
    public let threadId: String
    public let title: String?
    public let createdAt: Date?
    public let titleIsPlaceholder: Bool?
}

public struct CompactionEvent: Codable, Sendable, Hashable {
    public enum Status: String, Codable, Sendable { case started, completed, failed, skipped }
    public let threadId: String
    public let status: Status
    public let trigger: String
    public let tokensBefore: Int?
    public let tokensAfter: Int?
    public let messagesCompacted: Int?
    public let error: String?
    public let detail: String?
    public let idle: Bool?
}

public struct UpdateEvent: Codable, Sendable, Hashable {
    public enum Status: String, Codable, Sendable { case available, updating, failed }
    public let status: Status
    public let version: String
    public let errorCode: String?

    public init(status: Status, version: String, errorCode: String? = nil) { (self.status, self.version, self.errorCode) = (status, version, errorCode) }
}

public struct PageEvent: Codable, Sendable, Hashable {
    public let extensionId: String
    public let page: String
}

public enum ThreadMode: String, Codable, Sendable { case single, multi }

public struct Viewer: Codable, Sendable, Hashable {
    public let id: String?
    public let name: String?

    public init(id: String?, name: String?) {
        self.id = id
        self.name = name
    }
}

public struct Welcome: Codable, Sendable {
    public struct Turn: Codable, Sendable, Hashable {
        public let threadId: String
        public let state: TurnState
        public let step: TurnStep?
    }
    public struct WaitingCard: Codable, Sendable, Hashable {
        public let id: String
        public let threadId: String
    }
    public struct Snapshot: Codable, Sendable {
        public let turns: [Turn]
        public let computer: ComputerStatus?
        public let questionCards: [WaitingCard]?
    }
    public let `protocol`: Int
    public let streamId: String
    public let seq: Int
    public let resumed: Bool
    public let you: Viewer
    public let threadMode: ThreadMode?
    public let snapshot: Snapshot
}

public struct SendAck: Codable, Sendable, Hashable {
    public let messageId: String
    public let seq: Int
    public let queued: Bool
    public let duplicate: Bool
}

public struct Nack: Codable, Sendable, Hashable, Error {
    public let code: String
    public let message: String
    public let retryAfterMs: Int?

    public init(code: String, message: String, retryAfterMs: Int? = nil) {
        self.code = code
        self.message = message
        self.retryAfterMs = retryAfterMs
    }

    /// What to tell the person about a message the runtime did not store.
    public var explanation: String {
        switch code {
        case "unknown_thread": "This conversation no longer exists."
        case "unavailable": "The agent is still starting."
        case "refused": message
        default: "The message could not be sent."
        }
    }
}

public struct AudioFormat: Codable, Sendable, Hashable {
    public let encoding: String
    public let sampleRate: Double
    public let channels: Int
}

public enum VoiceEvent: Sendable, Equatable {
    case ready(AudioFormat)
    case live(hasDesktop: Bool)
    case ended
    /// The person spoke over the agent: drop the audio that is not played yet.
    case clear
    case caption(role: String, text: String, heard: Int?)
    case failed(String)
}

public enum DictationEvent: Sendable, Equatable {
    case ready(AudioFormat)
    case delta(String)
    case result(String)
    case failed(String)
}

public struct VoiceOptions: Codable, Sendable, Hashable {
    public struct Screen: Codable, Sendable, Hashable {
        public let width: Int
        public let height: Int
        public init(width: Int, height: Int) {
            self.width = width
            self.height = height
        }
    }
    public var threadId: String?
    public var computer: Bool?
    public var screen: Screen?

    public init(threadId: String? = nil, computer: Bool? = nil, screen: Screen? = nil) {
        self.threadId = threadId
        self.computer = computer
        self.screen = screen
    }
}

/// What the socket delivers, in stream order.
public enum SocketEvent: Sendable {
    case status(ConnectionStatus)
    case welcome(Welcome)
    case message(Message)
    case turn(TurnEvent)
    case thread(ThreadEvent)
    case context(ContextUsage)
    case compaction(CompactionEvent)
    case computer(ComputerStatus)
    case update(UpdateEvent)
    case page(PageEvent)
    case sent(id: String, SendAck)
    case refused(id: String, Nack)
    case voice(VoiceEvent)
    case dictation(DictationEvent)
    case audio(Data)
}

public enum ConnectionStatus: Sendable, Equatable {
    case connecting, connected, disconnected
    /// The runtime speaks another protocol version.
    case unsupported
}
