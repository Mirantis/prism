import Foundation
import PrismGeneratedUI
import PrismRuntime
import Testing

@testable import PrismApp

@MainActor
@Suite struct WordsTests {
    /// The cases that the web UI's tests read too.
    private struct Shared: Decodable {
        struct Greeting: Decodable { let hour: Int; let text: String }
        struct Share: Decodable { let tokens: Int; let window: Int; let text: String }
        let greeting: [Greeting]
        let contextShare: [Share]
        struct Graph: Decodable {
            struct Edge: Decodable, Equatable { let from: String, to: String, optional: Bool, path: String }
            let name: String, workflow: Workflow, width: CGFloat, height: CGFloat, steps: [String], edges: [Edge]
        }
        let workflowLayout: [Graph]
    }

    @Test func saysTheSameAsTheWeb() throws {
        let file = URL(filePath: #filePath).appending(path: "../../../../web/src/lib/shared-cases.json").standardized
        let shared = try JSONDecoder().decode(Shared.self, from: Data(contentsOf: file))
        for item in shared.greeting { #expect(WelcomeView.greeting(hour: item.hour) == item.text) }
        for item in shared.contextShare { #expect(ContextBreakdownView.percent(item.tokens, of: item.window) == item.text) }
        for item in shared.workflowLayout {
            let layout = WorkflowLayout(item.workflow)
            #expect(layout.size == CGSize(width: item.width, height: item.height), "\(item.name)")
            #expect(layout.nodes.map(\.id) == item.steps, "\(item.name)")
            #expect(layout.edges.map { Shared.Graph.Edge(from: $0.from, to: $0.to, optional: $0.isOptional, path: Self.path($0.points)) } == item.edges, "\(item.name)")
        }
    }

    /// The line as the web UI writes it: a move, then steps across and down.
    private static func path(_ points: [CGPoint]) -> String {
        let steps = zip(points, points.dropFirst()).map { $0.y == $1.y ? "H \(Int($1.x))" : "V \(Int($1.y))" }
        return (["M \(Int(points[0].x)) \(Int(points[0].y))"] + steps).joined(separator: " ")
    }

    @Test(arguments: [
        ("* * * * *", "Every minute"), ("*/15 * * * *", "Every 15 minutes"), ("0 * * * *", "Every hour"), ("0 */6 * * *", "Every 6 hours"),
        ("5 9 * * *", "Every day at 09:05"), ("0 9 * * 1-5", "Weekdays at 09:00"), ("0 9 * * 7", "Every Sunday at 09:00"), ("30 8 1 * *", "Day 1 of every month at 08:30"),
        ("0 9 * 1 *", "0 9 * 1 *"), ("0 9,17 * * *", "0 9,17 * * *"), ("0 9 * * -1", "0 9 * * -1"), ("0 9 * * 8", "0 9 * * 8"), ("not a schedule", "not a schedule"),
    ])
    func saysAScheduleInWords(line: String, words: String) { #expect(CronText.describe(line) == words) }

    @Test func saysWhereMessagesGo() throws {
        func channel(_ fields: [String: JSONValue]) throws -> ChannelMapping {
            try JSONValue.object(["id": "m", "agentName": "Ada", "linkedAt": "2026-12-01T10:00:00.000Z", "isMain": false].merging(fields) { $1 }).decoded(as: ChannelMapping.self)
        }
        let slack = try channel(["channelId": "C1", "channelName": "releases"])
        #expect(DeliverTo.slack.sentence(["C1", "C2"], [slack]) == "Sends to Slack: #releases, C2")
        #expect(DeliverTo.none.sentence([], []) == "Sends no message")
        #expect(try channel(["conversationId": "19:x", "channelName": "Release room"]).title == "Release room")
        #expect(try channel(["channelId": "C1", "channelName": "#releases"]).title == "#releases")
    }

    @Test func saysWhatACheckLooksAt() throws {
        let command = try JSONValue.object(["kind": "command", "command": "ls inbox"]).decoded(as: EventCheck.self)
        #expect(command.summary == "ls inbox" && command.parts.map(\.name) == ["Command"])
        let tool = try JSONValue.object(["kind": "mcp", "server": "issues", "tool": "list", "arguments": ["open": true], "jq": ".[]"]).decoded(as: EventCheck.self)
        #expect(tool.summary == "issues / list")
        #expect(tool.parts.map(\.text) == ["issues", "list", #"{"open":true}"#, ".[]"])
    }

    @Test func readsLinks() {
        let id = "7f0c1a52-1111-4a6b-9c1d-000000000003"
        #expect(AppLink(AppLink.url(of: id)) == .conversation(id))
        #expect(AppLink(URL(string: "PRISM://Conversation/\(id.uppercased())")!) == .conversation(id))
        #expect(AppLink(URL(string: "prism://new?text=Hi%20there%20%26%20more")!) == .new(text: "Hi there & more"))
        #expect(AppLink(URL(string: "prism://new")!) == .new(text: ""))
        for bad in ["prism://conversation/../etc", "prism://conversation", "prism://delete/\(id)", "https://conversation/\(id)"] { #expect(AppLink(URL(string: bad)!) == nil) }
    }

    @Test func aFileOrAScriptNeverOpensFromAConversation() {
        for link in ["file:///etc/hosts", "JavaScript:alert(1)", "data:text/html,x"] {
            #expect(LinkOpener.decide(URL(string: link)!, policy: .always, trusted: ["file", "javascript", "data"]) == .refuse, "\(link)")
        }
        #expect(LinkOpener.decide(URL(string: "obsidian://open")!, policy: .ask, trusted: ["obsidian"]) == .open)
        #expect(LinkOpener.decide(URL(string: "obsidian://open")!, policy: .ask, trusted: []) == .ask("obsidian"))
    }

    @Test func aNotificationHasNoMarkup() {
        #expect(Signals.plain("## Done\n\n**All 12** tests [pass](https://example.com).") == "Done\n\nAll 12 tests pass.")
        #expect(Signals.plain("```swift\nlet a = 1\n```") == "let a = 1")
        #expect(Signals.plain(String(repeating: "a", count: 900)).count == 400)
    }

    @Test func theAppMovesWholeAndReplacesAnOlderCopy() throws {
        let files = FileManager.default
        // Outside the home folder, where a move leaves the first copy.
        let folder = files.temporaryDirectory.appending(path: "prism-tests-" + UUID().uuidString)
        let (app, target) = (folder.appending(path: "Downloads/Prism.app"), folder.appending(path: "Applications/Prism.app"))
        try files.createDirectory(at: app.appending(path: "Contents"), withIntermediateDirectories: true)
        try "new".write(to: app.appending(path: "Contents/version"), atomically: true, encoding: .utf8)
        try ApplicationsFolder.move(app, to: target)
        #expect(try String(contentsOf: target.appending(path: "Contents/version"), encoding: .utf8) == "new")
        #expect(try files.contentsOfDirectory(atPath: folder.appending(path: "Applications").path()) == ["Prism.app"])
        #expect(!ApplicationsFolder.isIn(target) && ApplicationsFolder.isIn(URL(filePath: "/Applications/Prism.app")))
    }

    @Test func namesTheFileOfAChart() throws {
        func chart(_ title: String) throws -> GeneratedUI.Chart {
            let ui: JSONValue = ["id": "u", "type": "generated_ui", "version": 1, "root": "c", "elements": ["c": ["type": "Chart", "props": ["title": .string(title), "kind": "bar", "categories": ["a"], "series": [["name": "s", "values": [1]]]]]]]
            guard case .chart(let chart)? = try ui.decoded(as: GeneratedUI.self).elements["c"] else { throw CancellationError() }
            return chart
        }
        #expect(ChartPicture.fileName(try chart("Cost: May/June")) == "Cost- May-June.png")
        #expect(ChartPicture.fileName(try chart("  ")) == "Chart.png")
    }
}
