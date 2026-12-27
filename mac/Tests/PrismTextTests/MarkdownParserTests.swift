import Foundation
import Testing
@testable import PrismText

@Suite struct MarkdownParserTests {
    @Test func keepsBlocksInReadingOrder() {
        let blocks = MarkdownParser.blocks("# Title\n\nHello **you**\n\n```swift\nlet a = 1\nlet b = 2\n```\n\n---\n\n> quoted")
        #expect(blocks.map(\.kind) == [.heading(level: 1), .paragraph, .code(language: "swift"), .rule, .paragraph])
        #expect(String(blocks[2].text.characters) == "let a = 1\nlet b = 2")
        #expect(blocks.map(\.isQuoted) == [false, false, false, false, true])
    }

    @Test func marksOnlyTheFirstParagraphOfAnItem() {
        let blocks = MarkdownParser.blocks("1. one\n\n   more\n2. two\n   - nested")
        #expect(blocks.map(\.kind) == [
            .listItem(marker: "1.", depth: 0), .listItem(marker: nil, depth: 0),
            .listItem(marker: "2.", depth: 0), .listItem(marker: "•", depth: 1),
        ])
    }

    @Test func readsATable() {
        let blocks = MarkdownParser.blocks("| A | B |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |")
        guard case .table(let rows) = blocks.first?.kind else { Issue.record("no table"); return }
        #expect(rows.map { $0.map { String($0.characters) } } == [["A", "B"], ["1", "2"], ["3", "4"]])
    }
}
