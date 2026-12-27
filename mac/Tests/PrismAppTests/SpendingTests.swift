import Foundation
import Testing

@testable import PrismApp

@Suite struct SpendingTests {
    /// The cases that the web UI's tests read too.
    private struct Shared: Decodable {
        struct Mention: Decodable { let text: String; let name: String }
        struct Model: Decodable { let model: String; let name: String }
        struct Month: Decodable { let days: [String: Double]; let totals: MonthTotals }
        let mentionNames: [Mention]
        let shortModel: [Model]
        let monthTotals: [Month]
    }

    @Test func saysTheSameAsTheWeb() throws {
        let file = URL(filePath: #filePath).appending(path: "../../../../web/src/lib/shared-cases.json").standardized
        let shared = try JSONDecoder().decode(Shared.self, from: Data(contentsOf: file))
        for item in shared.mentionNames { #expect(SpendingWords.names(item.text) == item.name) }
        for item in shared.shortModel { #expect(SpendingWords.model(item.model) == item.name) }
        for item in shared.monthTotals { #expect(MonthTotals(item.days.sorted { $0.key < $1.key }.map { ($0.key, $0.value) }) == item.totals) }
    }

    @Test func comparesThisMonthWithTheSameDaysOfTheLastOne() {
        func text(_ last: Double, _ now: Double) -> String { MonthTotals([("2026-10-02", last), ("2026-10-30", 500), ("2026-11-02", now)]).comparison }
        #expect(text(10, 8).hasPrefix("−20 % vs. "))
        #expect(text(10, 13).hasPrefix("+30 % vs. "))
        #expect(text(10, 10).hasPrefix("Same as "))
        #expect(text(0, 3).hasPrefix("Nothing spent ") && text(0, 0) == "Nothing spent yet")
        #expect(MonthTotals([]).comparison.isEmpty)
    }

    @Test(arguments: [(0.0, 0.01), (0.004, 0.005), (0.53, 1), (1.0, 1), (13.2, 20), (201, 500)]) func theAxisEndsOnARoundNumber(most: Double, top: Double) {
        #expect(abs(SpendingWords.top(most) - top) < 1e-9)
    }

    @Test func aSmallAmountIsNotNothing() {
        #expect(SpendingWords.money(0.004).hasPrefix("< "))
        #expect(!SpendingWords.money(0).hasPrefix("<"))
    }

    @Test func aLabelIsTheDayItself() { #expect(SpendingPeriod.day.label("2026-11-18").contains("18") && SpendingPeriod.month.label("2026-11-01", isLong: true).contains("2026")) }
}
