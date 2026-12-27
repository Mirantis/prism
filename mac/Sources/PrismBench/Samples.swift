import Foundation
import PrismRuntime
import PrismText

/// Invented conversations for speed checks and pictures.
enum Samples {
    static let reply = """
        ## Release check for *Orbit*

        I compared the **three candidate builds**. Build `2.4.1` is the only one that passes every check. [The report](https://example.com/report) has the details.

        1. Start-up is **18% faster** than the last release.
        2. Memory stays under `200 MB` for the whole run.
           - The image cache clears after each session.
           - Nothing grows overnight.
        3. One warning is left, and it is harmless.

        | Build | Tests | Start-up | Verdict |
        |---|---|---|---|
        | 2.3.9 | 412 of 412 | 310 ms | Slow |
        | 2.4.0 | 409 of 412 | 262 ms | Three tests fail |
        | 2.4.1 | 412 of 412 | 254 ms | Ready |

        > Ship it on Tuesday, so there is a full week to watch it.

        ```swift
        // Retry with a growing delay.
        func retry<T>(_ times: Int, _ work: () async throws -> T) async throws -> T {
            for attempt in 0..<times {
                if let value = try? await work() { return value }
                try await Task.sleep(for: .milliseconds(100 << attempt))
            }
            throw RetryError(message: "Gave up after \\(times) tries")
        }
        ```

        - [x] Tag the build
        - [ ] Send the release note
        """

    static let ui: JSONValue = [
        "type": "generated_ui", "version": 1, "id": "ui1", "root": "root",
        "elements": [
            "root": ["type": "Card", "props": ["title": "Clean up feature flags"], "children": ["t", "f", "d", "table", "l", "a"]],
            "t": ["type": "Text", "props": ["text": "Nobody has used these flags for 90 days."]],
            "f": ["type": "Fields", "props": ["fields": [["label": "Owner", "value": "Ada Example"], ["label": "Rollout", "value": "100%"]]]],
            "d": ["type": "Divider"],
            "table": ["type": "Table", "props": ["columns": ["Flag", "Days"], "rows": [["new-editor", "120"], ["fast-sync", "94"]]]],
            "l": ["type": "Checklist", "props": ["items": [["text": "Find the call sites", "done": true], ["text": "Open the pull request", "done": false]]]],
            "a": ["type": "Actions", "children": ["b1", "b2"]],
            "b1": ["type": "Button", "props": ["label": "Remove both", "style": "primary"]],
            "b2": ["type": "Button", "props": ["label": "Keep them"]],
        ],
    ]

    static func conversation(_ count: Int, open: Bool = false) -> [TranscriptRow] {
        (0..<count).map { row($0, open: open) }
    }

    /// Every agent message has a chart of its own, of each kind in turn.
    static func charts(_ count: Int) -> [TranscriptRow] {
        (0..<count).map { index in
            guard index % 2 == 1 else {
                return TranscriptRow(id: "c\(index)", kind: .message(Message(id: "c\(index)", threadId: "t", role: .user, content: "And the week before?"), .stored), side: .own, time: "09:43")
            }
            let kind = ["bar", "line", "area", "pie"][index / 2 % 4]
            let values = (0..<12).map { JSONValue.number(Double(($0 * 7 + index * 3) % 23 + 2)) }
            let chart: JSONValue = [
                "type": "generated_ui", "version": 1, "id": .string("chart\(index)"), "root": "root",
                "elements": ["root": ["type": "Chart", "props": [
                    "kind": .string(kind), "title": .string("Deploys \(index)"), "categories": .array((1...12).map { .string("W\($0)") }),
                    "series": [["name": "Production", "values": .array(values)], ["name": "Staging", "values": .array(values.reversed())]],
                ]]],
            ]
            return TranscriptRow(id: "c\(index)", kind: .message(Message(id: "c\(index)", threadId: "t", role: .agent, content: "Deploys", blocks: [chart]), .stored), time: "09:44")
        }
    }

    private static func row(_ index: Int, open: Bool) -> TranscriptRow {
        let id = "m\(index)"
        func message(_ role: MessageRole, _ text: String, calls: [ToolCall]? = nil, blocks: [JSONValue]? = nil) -> TranscriptRow.Kind {
            .message(Message(id: id, threadId: "t", role: role, content: text, toolCalls: calls, blocks: blocks), .stored)
        }
        let calls = [
            ToolCall(tool: "shell_exec", input: #"{"command":"npm run test --workspace=orbit"}"#, output: "412 tests passed\nTime: 31.2 s", success: true),
            ToolCall(tool: "web_fetch", input: #"{"url":"https://example.com/status"}"#, output: "", success: false),
        ]
        let opened: Set<String> = open ? ["tools:" + id, "call:\(id):0", "think:" + id] : []
        switch index % 6 {
        case 0: return TranscriptRow(id: id, kind: message(.user, "Can you compare the three Orbit builds and tell me which one is ready?\nI need it before lunch."), side: .own, time: "09:41")
        case 1:
            return TranscriptRow(id: id, kind: message(.agent, reply, calls: calls, blocks: [["type": "reasoning", "text": "The person wants one answer, so I run the full checks first."]]),
                                 time: "09:42", open: opened)
        case 2: return TranscriptRow(id: id, kind: message(.user, "Great, thanks!"), side: .own, time: "09:43")
        case 3: return TranscriptRow(id: id, kind: message(.agent, "Clean up feature flags", blocks: [ui]), time: "09:44")
        case 4: return TranscriptRow(id: id, kind: message(.user, "I can take the second one."), side: .other("Grace Example"), time: "09:50")
        default: return TranscriptRow(id: id, kind: message(.agent, "Done. The pull request is open, and the checks run now."), time: "09:51")
        }
    }
}
