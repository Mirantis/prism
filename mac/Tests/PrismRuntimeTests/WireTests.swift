import Foundation
import Testing

@testable import PrismRuntime

enum Fixtures {
    static func url(_ name: String) -> URL {
        URL(filePath: #filePath).appending(path: "../../../../backend/src/protocol/fixtures/\(name)").standardized
    }
}

@Suite struct WireTests {
    @Test func decodesTheStoredGeneratedUI() throws {
        let fixture = try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: Fixtures.url("generated-ui-message.json")))
        let ui = try fixture["blocks"]!.array![0].decoded(as: GeneratedUI.self)
        #expect(ui.pressed?.elementId == "keep")
        guard case .chart(let chart)? = ui.elements["per-day"] else { return #expect(Bool(false)) }
        #expect(chart.series.first?.values == [3, 5, 2])
        #expect(try ui.json.decoded(as: GeneratedUI.self) == ui)
    }

    /// Every component type in the runtime's schema has a case of its own here.
    @Test func knowsEveryComponentOfTheSchema() throws {
        let schema = try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: Fixtures.url("generated-ui.schema.json")))
        let names = schema["$defs"]!["element"]!["oneOf"]!.array!.compactMap { $0["$ref"]?.string?.split(separator: "/").last.map(String.init) }
        #expect(names.count == 14)
        for name in names {
            let element = try? JSONValue.object(["type": .string(name), "props": Self.props[name] ?? [:], "children": []]).decoded(as: GeneratedUI.Element.self)
            if case .unknown = element { Issue.record("\(name) is unknown") }
            #expect(element != nil, "\(name)")
        }
    }

    static let props: [String: JSONValue] = [
        "Heading": ["text": "a"], "Text": ["text": "a"], "Note": ["text": "a"], "Fields": ["fields": [["label": "a", "value": "b"]]],
        "Table": ["columns": ["a"], "rows": [["b"]]], "Checklist": ["items": [["text": "a", "done": true]]],
        "Chart": ["kind": "bar", "title": "t", "categories": ["a"], "series": [["name": "s", "values": [1]]]],
        "Comparison": ["rows": ["a"], "options": [["title": "x", "values": ["1"]]]], "Image": ["attachment": "attachment:1", "alt": "a"],
        "LinkButton": ["label": "a", "url": "https://example.com"], "Button": ["label": "a"],
    ]

    @Test func aBrokenTreeIsNotDrawn() {
        let missing: JSONValue = ["type": "generated_ui", "version": 1, "id": "u", "root": "r",
                                  "elements": ["r": ["type": "Card", "children": ["gone"]]]]
        #expect((try? missing.decoded(as: GeneratedUI.self)) == nil)
        let newer: JSONValue = ["type": "generated_ui", "version": 2, "id": "u", "root": "r", "elements": ["r": ["type": "Divider"]]]
        #expect((try? newer.decoded(as: GeneratedUI.self)) == nil)
    }

    @Test func oneUnreadableEntryLeavesTheOthers() throws {
        let list = try JSONDecoder().decode(Lenient<CodingAgentUsage>.self, from: Data(#"[{"agent":"codex","usedPercent":3},{"agent":7}]"#.utf8))
        #expect(list.elements.map(\.agent) == ["codex"])
    }

    @Test func errorsHaveTheRuntimesOwnText() {
        let error = RuntimeClient.error(status: 409, data: Data(#"{"error":"Already pressed","issues":["a","b"]}"#.utf8))
        #expect(error.errorDescription == "Already pressed")
        #expect(error.issues == ["a", "b"])
        #expect(RuntimeClient.error(status: 502, data: Data("bad gateway".utf8)).message == "The runtime answered 502: bad gateway")
    }

    @Test func buildsAddressesUnderAPath() {
        let client = RuntimeClient(baseURL: URL(string: "https://host.example/prism/")!)
        #expect(client.url("/agents/me").absoluteString == "https://host.example/prism/agents/me")
        #expect(client.webSocketURL("/api/ws").absoluteString == "wss://host.example/prism/api/ws")
        #expect(client.url("/x", ["a": "1 2", "b": nil]).absoluteString == "https://host.example/prism/x?a=1%202")
    }
}
