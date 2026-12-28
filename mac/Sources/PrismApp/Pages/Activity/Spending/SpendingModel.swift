import Foundation
import Observation
import PrismRuntime

/// What the Spending page shows: the periods, the one the person chose, and where the money went.
@MainActor @Observable final class SpendingModel {
    struct Choice: Hashable { var length = SpendingPeriod.day; var period: String? }

    private static let page = 20
    var choice = Choice()
    private(set) var days: SpendPeriods?
    private(set) var summary: SpendSummary?
    private(set) var threads: [ThreadSpend] = []
    private(set) var error: String?
    private var longer: SpendPeriods?
    private var next: Int?
    @ObservationIgnored private let client: RuntimeClient

    init(client: RuntimeClient) { self.client = client }

    var periods: [SpendPeriods.Period]? {
        choice.length == .day ? days?.periods.suffix(SpendingPeriod.day.count) : longer?.period == choice.length.rawValue ? longer?.periods : nil
    }
    var selected: SpendPeriods.Period? { choice.period.flatMap { start in periods?.first { $0.start == start } } }
    var range: (from: Date, to: Date)? {
        if let selected { return (selected.from, selected.to) }
        guard let first = periods?.first, let last = periods?.last else { return nil }
        return (first.from, last.to)
    }
    /// No call in two months.
    var isEmpty: Bool { days?.periods.allSatisfy { $0.calls == 0 } == true }
    var hasMore: Bool { next != nil }

    /// Reads all of it now, then once a minute.
    func follow() async {
        while !Task.isCancelled {
            await load()
            try? await Task.sleep(for: .seconds(60))
        }
    }

    func load() async {
        do {
            let length = choice.length
            async let days = client.spendingPeriods("day", count: MonthTotals.days)
            if length != .day { longer = try await client.spendingPeriods(length.rawValue, count: length.count) }
            self.days = try await days
            guard let range else { return }
            async let summary = client.spending(from: range.from, to: range.to)
            let threads = try await client.spendingThreads(from: range.from, to: range.to, limit: Self.page)
            self.summary = try await summary
            // The pages below the first stay on the screen when a minute passes.
            if self.threads.count <= Self.page || self.threads.first?.threadId != threads.threads.first?.threadId { (self.threads, next) = (threads.threads, threads.nextOffset) }
            error = nil
        } catch {
            if !Task.isCancelled { self.error = error.localizedDescription }
        }
    }

    func loadMore() async {
        guard let next, let range else { return }
        do {
            let page = try await client.spendingThreads(from: range.from, to: range.to, offset: next, limit: Self.page)
            threads += page.threads.filter { thread in !threads.contains { $0.id == thread.id } }
            self.next = page.nextOffset
        } catch { self.error = error.localizedDescription }
    }

    func choose(_ length: SpendingPeriod) { choice = Choice(length: length); threads = [] }
    func choose(period start: String?) { choice.period = start == choice.period ? nil : start; threads = [] }
}
