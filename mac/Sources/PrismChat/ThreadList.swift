import Foundation
import PrismRuntime

public struct ThreadGroup: Sendable, Identifiable {
    public let title: String
    public let threads: [ConversationThread]
    public var id: String { title }

    /// Splits the conversations by the day they started on, newest first.
    public static func groups(of threads: [ConversationThread], now: Date = Date(), calendar: Calendar = .current) -> [ThreadGroup] {
        let today = calendar.startOfDay(for: now)
        func cutoff(_ days: Int) -> Date { calendar.date(byAdding: .day, value: -days, to: today)! }
        let limits = [("Today", today), ("Yesterday", cutoff(1)), ("Previous 7 Days", cutoff(7)), ("Previous 30 Days", cutoff(30))]
        var groups: [(String, [ConversationThread])] = []
        for thread in threads.sorted(by: { $0.createdAt > $1.createdAt }) {
            let title = limits.first { thread.createdAt >= $0.1 }?.0 ?? "Older"
            if groups.last?.0 == title { groups[groups.count - 1].1.append(thread) } else { groups.append((title, [thread])) }
        }
        return groups.map { ThreadGroup(title: $0.0, threads: $0.1) }
    }
}

extension ConversationThread {
    /// Its title, else the folder it was started in, else when it started.
    public var displayName: String {
        if let title, !title.isEmpty { return title }
        if let folder = workspaceRoot?.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last { return String(folder) }
        return createdAt.formatted(.dateTime.month(.abbreviated).day().hour().minute())
    }
}
