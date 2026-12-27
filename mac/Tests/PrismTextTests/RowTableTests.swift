import CoreGraphics
import Testing

@testable import PrismText

@Suite struct RowTableTests {
    @Test func copiesOneLineForEachRow() {
        let table = RowTable(rect: .zero, cells: [["Day", "Cost"], ["Mon\nday", "1\t2"], ["", "3"]])
        #expect(table.text == "Day\tCost\nMon day\t1 2\n\t3")
    }
}
