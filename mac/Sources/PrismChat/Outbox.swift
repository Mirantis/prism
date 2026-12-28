import Foundation
import PrismRuntime

/// A message of this person that the runtime has not stored yet.
public struct PendingMessage: Codable, Sendable, Hashable, Identifiable {
    public var message: Message
    /// Why it was not stored. `nil` while it is on its way.
    public var failure: String?
    public var id: String { message.id }
}

/// The messages on their way. Each keeps its id, so sending one again never stores it twice.
public struct Outbox: Sendable {
    /// In UTF-16 units, as the runtime counts them.
    public static let longestText = 200_000
    public private(set) var messages: [PendingMessage] = []

    public init(_ messages: [PendingMessage] = []) { self.messages = messages }

    public mutating func add(_ message: Message) { messages.append(PendingMessage(message: message)) }

    @discardableResult
    public mutating func remove(_ id: String) -> PendingMessage? {
        messages.firstIndex { $0.id == id }.map { messages.remove(at: $0) }
    }

    public mutating func fail(_ id: String, _ reason: String) { edit(id) { $0.failure = reason } }

    /// Marks a failed message as on its way again.
    public mutating func retry(_ id: String) -> Message? {
        edit(id) { $0.failure = nil }
        return messages.first { $0.id == id }?.message
    }

    public var unsent: [Message] { messages.filter { $0.failure == nil }.map(\.message) }
    public func messages(in thread: String) -> [PendingMessage] { messages.filter { $0.message.threadId == thread } }

    private mutating func edit(_ id: String, _ change: (inout PendingMessage) -> Void) {
        if let index = messages.firstIndex(where: { $0.id == id }) { change(&messages[index]) }
    }
}
