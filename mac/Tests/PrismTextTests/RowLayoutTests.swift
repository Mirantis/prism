import Foundation
import PrismRuntime
import Testing
@testable import PrismText

@Suite struct RowLayoutTests {
    private func layout(_ markdown: String, width: CGFloat = 400) -> RowLayout {
        RowLayout(blocks: MarkdownParser.blocks(markdown), width: width)
    }

    @Test func growsWhenItGetsNarrower() {
        let text = String(repeating: "several words that wrap ", count: 20)
        #expect(layout(text, width: 200).height > layout(text, width: 600).height)
    }

    @Test func findsTheCharacterUnderAPoint() {
        let row = layout("First paragraph\n\nSecond paragraph")
        let second = (row.text as NSString).range(of: "Second")
        let rect = row.rects(for: second.location..<second.location + second.length)[0]
        #expect(row.index(at: CGPoint(x: rect.minX, y: rect.midY)) == second.location)
        #expect(row.index(at: CGPoint(x: 1000, y: 1000)) == row.text.utf16.count)
    }

    @Test func findsALink() {
        let row = layout("See [the page](https://example.com/a) now")
        let rect = row.rects(for: row.links[0].range)[0]
        #expect(row.link(at: CGPoint(x: rect.midX, y: rect.midY))?.absoluteString == "https://example.com/a")
        #expect(row.link(at: CGPoint(x: 2, y: rect.midY)) == nil)
    }

    @Test func putsTableCellsSideBySideInsideTheWidth() {
        let row = layout("| Name | Text |\n|---|---|\n| a | \(String(repeating: "long ", count: 60)) |", width: 300)
        #expect(row.text.hasPrefix("Name\tText\na\tlong"))
        #expect(row.lines[0].baseline == row.lines[1].baseline)
        #expect(row.decorations.allSatisfy { $0.rect.maxX <= 301 })
    }

    @Test func aTableWithManyColumnsGoesOnBelow() throws {
        let names = (1...20).map { "Column\($0)" }
        let row = layout("|" + names.joined(separator: "|") + "|\n|" + String(repeating: "---|", count: 20) + "\n|" + names.map { $0.lowercased() }.joined(separator: "|") + "|", width: 720)
        #expect(row.decorations.allSatisfy { $0.rect.maxX <= 721 })
        #expect(row.lines.allSatisfy { $0.x + $0.width <= 721 })
        for name in names { #expect(row.text.contains(name)) }
        #expect(row.tables.count == 2)
        for table in row.tables { #expect(table.text == names.joined(separator: "\t") + "\n" + names.map { $0.lowercased() }.joined(separator: "\t")) }
    }

    @Test func theTextOfAGeneratedUIIsMarkdown() throws {
        let ui: JSONValue = ["id": "u", "type": "generated_ui", "version": 1, "root": "t", "elements": ["t": ["type": "Text", "props": ["text": "See **the** [page](https://example.com/a)"]]]]
        let made = try ui.decoded(as: GeneratedUI.self)
        let row = RowLayout(width: 400) { $0.add(made) }
        #expect(row.text == "See the page")
        #expect(row.links.map(\.url.absoluteString) == ["https://example.com/a"])
    }

    @Test func separatesListMarkersFromBlocks() {
        #expect(layout("- one\n- two").text == "•\u{A0}one\n•\u{A0}two")
    }
}
