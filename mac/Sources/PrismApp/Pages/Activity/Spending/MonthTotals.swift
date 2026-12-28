import Foundation

/// Today, this month and the last one, from days that end today.
struct MonthTotals: Codable, Equatable {
    /// Days enough for this month and the whole one before it.
    static let days = 62

    private(set) var today = 0.0
    private(set) var thisMonth = 0.0
    private(set) var lastMonth = 0.0
    /// Last month up to the same day as today.
    private(set) var lastMonthToDate = 0.0
    private(set) var dayOfMonth = 0
    private(set) var lastMonthStart: String?

    /// The days in order, each with its first date, `YYYY-MM-DD`.
    init(_ days: [(start: String, cost: Double)]) {
        guard let last = days.last else { return }
        let now = Self.parts(last.start)
        let before = now[1] == 1 ? [now[0] - 1, 12] : [now[0], now[1] - 1]
        (today, dayOfMonth) = (last.cost, now[2])
        lastMonthStart = String(format: "%d-%02d-01", before[0], before[1])
        for day in days {
            let date = Self.parts(day.start)
            if date.prefix(2) == now.prefix(2) { thisMonth += day.cost }
            guard Array(date.prefix(2)) == before else { continue }
            lastMonth += day.cost
            if date[2] <= dayOfMonth { lastMonthToDate += day.cost }
        }
    }

    private static func parts(_ date: String) -> [Int] {
        let parts = date.split(separator: "-").compactMap { Int($0) }
        return parts.count == 3 ? parts : [0, 0, 0]
    }

    /// This month beside the same days of the last one.
    var comparison: String {
        guard let lastMonthStart else { return "" }
        let days = "\(SpendingPeriod.month.label(lastMonthStart)) 1–\(dayOfMonth)"
        guard lastMonthToDate > 0 else { return thisMonth == 0 ? "Nothing spent yet" : "Nothing spent \(days)" }
        let change = Int(((thisMonth - lastMonthToDate) / lastMonthToDate * 100).rounded())
        return change == 0 ? "Same as \(days)" : "\(change > 0 ? "+" : "−")\(abs(change)) % vs. \(days)"
    }
}
