import Foundation
import PrismRuntime

extension ChatModel {
    /// Sends a message and waits for the reply that ends the turn.
    public func ask(_ text: String, in thread: String) async throws -> String {
        let conversation = conversation(thread)
        let notes = conversation.notes.count
        let id = send(text, in: thread)
        while true {
            try await Task.sleep(for: .milliseconds(80))
            if let reason = outbox.messages.first(where: { $0.id == id })?.failure { throw RuntimeError(message: reason) }
            if let failure = conversation.notes.dropFirst(notes).last(where: \.isError) { throw RuntimeError(message: failure.text) }
            guard let own = conversation.messages.firstIndex(where: { $0.id == id }) else { continue }
            if let last = conversation.stoppedAfter, let end = conversation.messages.firstIndex(where: { $0.id == last }), own <= end {
                throw RuntimeError(message: "The reply was stopped.")
            }
            guard conversation.turn == .idle else { continue }
            if let reply = conversation.messages[own...].last(where: { $0.role == .agent && $0.step != true }) { return reply.content }
        }
    }
}
