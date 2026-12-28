import Foundation
import Observation
import PrismRuntime
import PrismText

/// A line that the app wrote itself, such as a command's result. It stays after the stored message that was
/// last when it was written, because the clocks of this Mac and of the runtime can differ.
public struct Note: Sendable, Hashable, Identifiable {
    public let id: String
    public let text: String
    public let isError: Bool
    public let after: String?
}

/// One conversation: its stored messages, the app's notes and what the agent does now.
@MainActor
@Observable
public final class Conversation: Identifiable {
    /// More messages than this are let go from the far end.
    static let longest = 5_000
    static let pageSize = 50

    public let id: String
    public private(set) var messages: [Message] = []
    public internal(set) var notes: [Note] = []
    public internal(set) var hasOlder = false
    public internal(set) var isLoaded = false
    /// True from the moment that a window shows it, also while it waits for the runtime.
    @ObservationIgnored var isOpened = false
    public internal(set) var isLoadingOlder = false
    public internal(set) var loadError: String?
    /// True when the runtime no longer has it.
    public internal(set) var isMissing = false
    public internal(set) var turn: TurnState = .idle
    public internal(set) var step: TurnStep?
    public internal(set) var isCompacting = false
    /// The last message when somebody stopped a turn. The turn gives no reply to it or to what is before it.
    @ObservationIgnored var stoppedAfter: String?
    /// The parts of messages that the person opened.
    public private(set) var open: Set<String> = []
    private var ids: Set<String> = []
    private var noteCount = 0

    public init(id: String) { self.id = id }

    /// Replaces the messages with the runtime's newest page, and keeps older ones that join up with it.
    func load(_ page: [Message], hasOlder: Bool) {
        let page = page.sorted(by: Message.isInOrder)
        if let first = page.first, ids.contains(first.id) {
            let older = messages.prefix { Message.isInOrder($0, first) && $0.id != first.id }
            messages = older + page
        } else {
            messages = page
            self.hasOlder = hasOlder
        }
        if !isLoaded { self.hasOlder = hasOlder }
        ids = Set(messages.map(\.id))
        isLoaded = true
        loadError = nil
    }

    func prepend(_ page: [Message], hasOlder: Bool) {
        let new = page.filter { !ids.contains($0.id) }.sorted(by: Message.isInOrder)
        messages = new + messages
        ids.formUnion(new.map(\.id))
        self.hasOlder = hasOlder
    }

    /// Puts a message in its place, or replaces an earlier copy of it.
    func upsert(_ message: Message) {
        // An edit of a message from a page that is not loaded comes with that page.
        if hasOlder, !ids.contains(message.id), let first = messages.first, Message.isInOrder(message, first) { return }
        if ids.contains(message.id), let index = messages.lastIndex(where: { $0.id == message.id }) {
            messages.remove(at: index)
        }
        let place = messages.lastIndex { Message.isInOrder($0, message) }.map { $0 + 1 } ?? 0
        messages.insert(message, at: place)
        ids.insert(message.id)
        if messages.count > Self.longest {
            let extra = messages.prefix(messages.count - Self.longest)
            ids.subtract(extra.map(\.id))
            messages.removeFirst(extra.count)
            hasOlder = true
        }
    }

    public func addNote(_ text: String, isError: Bool = false) {
        noteCount += 1
        notes.append(Note(id: "note-\(noteCount)", text: text, isError: isError, after: messages.last?.id))
    }

    public func toggle(_ part: String) {
        if open.remove(part) == nil { open.insert(part) }
    }

    /// The rows on the screen: stored messages in order with the notes among them, then what is on its way.
    func rows(pending: [PendingMessage], viewer: Viewer?, now: Date = Date()) -> [TranscriptRow] {
        var rows: [TranscriptRow] = []
        rows.reserveCapacity(messages.count + 8)
        var following = Dictionary(grouping: notes) { note in
            note.after.map { ids.contains($0) ? $0 : messages.last?.id ?? "" } ?? ""
        }
        func addNotes(after id: String) {
            for note in following.removeValue(forKey: id) ?? [] { rows.append(TranscriptRow(id: note.id, kind: .note(note.text, isError: note.isError))) }
        }
        if hasOlder, messages.count >= Self.longest { rows.append(TranscriptRow(id: "longest", kind: .note("Older messages are in the web UI. The app shows the last \(Self.longest.formatted()).", isError: false))) }
        addNotes(after: "")
        var day: DateComponents?
        let labels = TimeLabels(now: now)
        func add(_ message: Message, _ delivery: TranscriptRow.Delivery) {
            let next = labels.day(of: message.createdAt)
            if next != day {
                day = next
                rows.append(TranscriptRow(id: "day-" + message.id, kind: .day(labels.title(of: message.createdAt))))
            }
            let kind: TranscriptRow.Kind = message.role == .system ? .note(message.content, isError: false) : .message(message, delivery)
            let opened = open.isEmpty ? open : open.filter { $0.contains(message.id) }
            rows.append(TranscriptRow(id: message.id, kind: kind, side: Self.side(of: message, viewer: viewer),
                                      time: labels.time(of: message.createdAt), open: opened))
        }
        for message in messages {
            if Self.isShown(message) { add(message, .stored) }
            addNotes(after: message.id)
        }
        for item in pending where !ids.contains(item.id) { add(item.message, item.failure.map { .failed($0) } ?? .sending) }
        if turn != .idle { rows.append(TranscriptRow(id: "working", kind: .working(queued: turn == .queued))) }
        return rows
    }

    /// A reply can be stored with no text and nothing else to show.
    private static func isShown(_ message: Message) -> Bool {
        message.hasText || message.toolCalls?.isEmpty == false || message.blocks?.isEmpty == false || message.attachments?.isEmpty == false
    }

    static func side(of message: Message, viewer: Viewer?) -> TranscriptRow.Side {
        guard message.role == .user else { return .agent }
        if message.triggeredBy == .agentMessage {
            let name = message.senderName ?? message.senderId ?? "Agent"
            return .other(message.agentMessageKind == .notice ? name : "\(name) · Agent")
        }
        // Until the runtime says who this is, every message counts as this person's own.
        guard let viewer = viewer?.id, let sender = message.senderId, sender != viewer else { return .own }
        return .other(message.senderName ?? sender)
    }
}

/// How dates read in a conversation: "Today", "Yesterday", a weekday, then a date.
struct TimeLabels {
    let now: Date
    let calendar = Calendar.current

    func day(of date: Date) -> DateComponents { calendar.dateComponents([.year, .month, .day], from: date) }
    func time(of date: Date) -> String { date.formatted(date: .omitted, time: .shortened) }

    func title(of date: Date) -> String {
        let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: date), to: calendar.startOfDay(for: now)).day ?? 0
        switch days {
        case 0: return "Today"
        case 1: return "Yesterday"
        case 2..<7: return date.formatted(.dateTime.weekday(.wide))
        default:
            let isThisYear = calendar.component(.year, from: date) == calendar.component(.year, from: now)
            return date.formatted(isThisYear ? .dateTime.month(.wide).day() : .dateTime.month(.wide).day().year())
        }
    }
}
