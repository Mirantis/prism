import Foundation
import PrismRuntime
import Synchronization
import Testing

@testable import PrismChat

@MainActor
@Suite struct ChatModelTests {
    nonisolated static let agent: JSONValue = ["agentId": "a", "userId": "u", "name": "Prism"]

    nonisolated static func json(_ message: Message) -> JSONValue { message.json }

    nonisolated static func thread(_ messages: [Message]) -> JSONValue {
        ["id": "t", "title": "Plans", "createdAt": "2026-12-01T10:00:00.000Z", "updatedAt": "2026-12-01T10:00:00.000Z", "messages": .array(messages.map(json))]
    }

    private func model(_ messages: [Message] = [], store: LocalStore = LocalStore(file: nil),
                       _ extra: @escaping StubRuntime.Handler = { _, _, _, _ in (404, ["error": "Not found"]) }) async -> ChatModel {
        let client = StubRuntime.client { method, path, query, body in
            switch (method, path) {
            case ("GET", "/agents/me"): (200, Self.agent)
            case ("GET", "/agents/threads"): (200, [Self.thread([])])
            case ("GET", "/agents/threads/t"):
                (200, Self.thread(query["before"] == nil ? messages : [message("old", -100)]))
            default: extra(method, path, query, body)
            }
        }
        let model = ChatModel(client: client, store: store, version: "1")
        await model.loadAgent()
        return model
    }

    @Test func aSentMessageLeavesTheOutboxWhenItsCopyArrives() async {
        let model = await model()
        await model.open("t")
        model.send("Hello", in: "t")
        let id = model.outbox.messages[0].id
        #expect(id == id.lowercased())
        #expect(model.rows(of: model.conversation("t")).last?.id == id)
        await model.handle(.message(Message(id: id, threadId: "t", role: .user, content: "Hello")))
        #expect(model.outbox.messages.isEmpty)
        #expect(model.conversation("t").messages.map(\.id) == [id])
    }

    @Test func anUnsentMessageSurvivesARestart() async throws {
        let store = LocalStore(file: nil)
        let first = await model(store: store)
        first.send("Later", in: "t")
        while await store.all(PendingMessage.self, in: .outbox).isEmpty { try await Task.sleep(for: .milliseconds(1)) }
        let second = await model(store: store)
        await second.start()
        #expect(second.outbox.unsent.map(\.content) == ["Later"])
        await second.stop()
    }

    @Test func aRefusalIsShownAndTheTextComesBack() async {
        let model = await model()
        model.send("Hello", in: "t")
        let id = model.outbox.messages[0].id
        await model.handle(.refused(id: id, Nack(code: "refused", message: "Office hours only")))
        #expect(model.outbox.messages[0].failure == "Office hours only")
        #expect(model.withdraw(id)?.content == "Hello")
        #expect(model.outbox.messages.isEmpty)
    }

    @Test func aRateLimitedMessageStaysOnItsWay() async {
        let model = await model()
        model.send("Hello", in: "t")
        await model.handle(.refused(id: model.outbox.messages[0].id, Nack(code: "rate_limited", message: "", retryAfterMs: 1)))
        #expect(model.outbox.unsent.count == 1)
    }

    @Test func loadsOlderPages() async {
        let page = (0..<50).map { message("m\($0)", Double($0)) }
        let model = await model(page)
        await model.open("t")
        let conversation = model.conversation("t")
        #expect(conversation.hasOlder)
        await model.loadOlder(conversation)
        #expect(conversation.messages.first?.id == "old")
        #expect(!conversation.hasOlder)
    }

    @Test func opensFromTheCopyOnDiskWithoutTheRuntime() async {
        let store = LocalStore(file: nil)
        await store.set([message("a", 1)], "t", in: .conversation)
        let offline = ChatModel(client: StubRuntime.client { _, _, _, _ in (500, ["error": "Down"]) }, store: store, version: "1")
        await offline.open("t")
        #expect(offline.conversation("t").messages.map(\.id) == ["a"])
    }

    @Test func aFailedReadOfTheConversationsShowsUntilOneWorks() async {
        let isDown = Mutex(false)
        let client = StubRuntime.client { _, path, _, _ in
            switch path {
            case "/agents/me": (200, Self.agent)
            case "/agents/threads": isDown.withLock { $0 } ? (500, ["error": "Down"]) : (200, [Self.thread([])])
            default: (404, ["error": "Not found"])
            }
        }
        let model = ChatModel(client: client, store: LocalStore(file: nil), version: "1")
        await model.loadAgent()
        #expect(!model.isThreadListStale)
        isDown.withLock { $0 = true }
        await model.loadThreads()
        #expect(model.isThreadListStale)
        #expect(model.threads.map(\.id) == ["t"])
        isDown.withLock { $0 = false }
        await model.loadThreads()
        #expect(!model.isThreadListStale)
    }

    @Test func aFailedTurnLeavesItsReasonInTheConversation() async throws {
        let model = await model([message("a", 1)])
        await model.open("t")
        await model.handle(.turn(try JSONValue.decodeTurn(["threadId": "t", "state": "running"])))
        #expect(model.conversation("t").turn == .running)
        await model.handle(.turn(try JSONValue.decodeTurn(["threadId": "t", "state": "idle", "outcome": "failed", "error": "No model"])))
        #expect(model.conversation("t").turn == .idle)
        #expect(model.conversation("t").notes.map(\.text) == ["No model"])
    }

    @Test func somebodyElsesAnswerReplacesTheCard() async throws {
        @Sendable nonisolated func card(_ status: String) -> JSONValue {
            ["type": "question_card", "id": "q", "status": .string(status), "otherMaxLength": 100,
             "questions": [["text": "Which?", "options": [["label": "A"], ["label": "B"]], "allowOther": false, "multiSelect": false]]]
        }
        var asked = message("a", 1)
        asked.blocks = [card("waiting")]
        let model = await model([asked]) { _, _, _, _ in (409, ["error": "Closed", "card": card("answered")]) }
        await model.open("t")
        #expect(model.waiting["t"] == ["q"])
        try await model.answer(asked.questionCard!, [.init(options: [0])], in: "a", thread: "t")
        #expect(model.conversation("t").messages[0].questionCard?.status == .answered)
        #expect(model.waiting["t"] == nil)
    }

    nonisolated private static func welcome(resumed: Bool = false) throws -> SocketEvent {
        let fields: JSONValue = ["protocol": 2, "streamId": "s", "seq": 0, "resumed": .bool(resumed), "you": ["id": "ada", "name": "Ada"], "snapshot": ["turns": []]]
        return .welcome(try fields.decoded(as: Welcome.self))
    }

    @Test func aConversationThatAWindowShowsStaysCurrent() async {
        let model = await model()
        await model.open("t")
        let shown = model.conversation("t")
        for index in 0..<ChatModel.mostRecent * 2 { _ = model.conversation("other-\(index)") }
        await model.handle(.message(message("new", 1)))
        #expect(shown.messages.map(\.id) == ["new"])
        #expect(model.conversation("t") === shown)
    }

    @Test func aWindowThatOpensBeforeTheRuntimeAnswersReadsItsHistory() async throws {
        let client = StubRuntime.client { _, path, _, _ in
            switch path {
            case "/agents/me": (200, Self.agent)
            case "/agents/threads": (200, [Self.thread([])])
            case "/agents/threads/t": (200, Self.thread([message("a", 1), message("b", 2)]))
            default: (404, ["error": "Not found"])
            }
        }
        let store = LocalStore(file: nil)
        await store.set([message("a", 1)], "t", in: .conversation)
        let model = ChatModel(client: client, store: store, version: "1")
        await model.open("t")
        let conversation = model.conversation("t")
        #expect(conversation.messages.map(\.id) == ["a"] && !conversation.isLoaded)
        await model.loadAgent()
        await model.handle(try Self.welcome())
        await model.handle(.message(message("c", 3)))
        for _ in 0..<500 where conversation.messages.count < 3 { try await Task.sleep(for: .milliseconds(2)) }
        #expect(conversation.messages.map(\.id) == ["a", "b", "c"] && conversation.isLoaded)
    }

    @Test func aCardThatWasAnsweredElsewhereLeavesTheBadge() async {
        func asked(_ status: String) -> Message {
            var asked = Message(id: "a", threadId: "elsewhere", role: .agent, content: "Which?")
            asked.blocks = [["type": "question_card", "id": "q", "status": .string(status), "otherMaxLength": 100,
                             "questions": [["text": "Which?", "options": [["label": "A"]], "allowOther": false, "multiSelect": false]]]]
            return asked
        }
        let model = await model()
        var moments = 0
        model.onMoment = { _ in moments += 1 }
        await model.handle(.message(asked("waiting")))
        #expect(model.waiting["elsewhere"] == ["q"] && moments == 1)
        await model.handle(.message(asked("answered")))
        #expect(model.waiting["elsewhere"] == nil && moments == 1)
    }

    @Test func aMessageThatIsTooLongIsNeverSent() async {
        let model = await model()
        let id = model.send(String(repeating: "a", count: Outbox.longestText + 1), in: "t")
        #expect(model.outbox.messages[0].failure != nil)
        model.retry(id)
        #expect(model.outbox.messages[0].failure != nil && model.outbox.unsent.isEmpty)
    }

    @Test func aQuestionWhoseTurnIsStoppedGetsNoLaterReply() async throws {
        let model = await model()
        await model.open("t")
        let answer = Task { try await model.ask("Plan my day", in: "t") }
        for _ in 0..<500 where model.outbox.messages.isEmpty { try await Task.sleep(for: .milliseconds(2)) }
        let own = try #require(model.outbox.messages.first).message
        await model.handle(.message(own))
        await model.handle(.turn(try JSONValue.decodeTurn(["threadId": "t", "state": "idle", "outcome": "cancelled"])))
        await model.handle(.message(Message(id: "later", threadId: "t", role: .agent, content: "Something else", createdAt: own.createdAt.addingTimeInterval(9))))
        await #expect(throws: RuntimeError.self) { try await answer.value }
    }

    @Test func slashCommandsRunThroughTheRuntime() async {
        let calls = Mutex<[String]>([])
        let model = await model { method, path, _, body in
            calls.withLock { $0.append("\(method) \(path)") }
            if path == "/agents/extensions/commands" { return (200, [["name": "roll", "description": "Roll dice", "extensionId": "dice"]]) }
            if path == "/agents/extensions/commands/roll/run" { return (200, ["kind": "reply", "text": .string("Rolled " + (body?["arguments"]?.string ?? ""))]) }
            return (200, [])
        }
        #expect(model.commands(matching: "/ro").map(\.name) == ["/roll"])
        #expect(model.commands(matching: "/").count == 9)
        #expect(await model.run("/roll 2d6", in: "t") { _ in })
        #expect(model.conversation("t").notes.map(\.text) == ["Rolled 2d6"])
        #expect(await model.run("/etc/hosts is a file", in: "t") { _ in } == false)
        #expect(await model.run("/skills run Weekly Report", in: "t") { _ in })
        #expect(calls.withLock { $0.contains("POST /agents/skills/Weekly%20Report/run") }, "\(calls.withLock { $0 })")
        #expect(calls.withLock { $0.contains("POST /agents/extensions/commands/roll/run") })
    }

    @Test func aConversationInAFolderIsMadeOnceUntilSomebodyWrites() async throws {
        let made = Mutex<[String]>([])
        let messages = Mutex<[Message]>([])
        let thread: @Sendable () -> JSONValue = {
            ["id": "f", "workspaceRoot": "/work/orbit", "createdAt": "2026-12-02T10:00:00.000Z", "updatedAt": "2026-12-02T10:00:00.000Z",
             "messages": .array(messages.withLock { $0.map(Self.json) })]
        }
        let model = await model { method, path, _, body in
            switch (method, path) {
            case ("POST", "/threads"): (200, { made.withLock { $0.append(body?["workspaceRoot"]?.string ?? "") }; return ["threadId": "f"] }())
            case ("GET", "/agents/threads/f"): (200, thread())
            default: (404, ["error": "Not found"])
            }
        }
        #expect(try await model.createThread(folder: "/work/orbit").displayName == "orbit")
        #expect(try await model.createThread(folder: "/work/orbit").id == "f")
        #expect(made.withLock { $0 } == ["/work/orbit"])
        messages.withLock { $0 = [message("a", 1)] }
        _ = try await model.createThread(folder: "/work/orbit")
        #expect(made.withLock { $0 }.count == 2)
    }

    @Test func twoWindowsThatAskForTheLatestConversationGetTheSameOne() async throws {
        let made = Mutex(0)
        let client = StubRuntime.client { method, path, _, _ in
            switch (method, path) {
            case ("GET", "/agents/me"): (200, Self.agent)
            case ("GET", "/agents/threads"): (200, [])
            case ("POST", "/agents/threads/get-or-create-latest"): (200, { made.withLock { $0 += 1 }; return Self.thread([]) }())
            default: (404, ["error": "Not found"])
            }
        }
        let model = ChatModel(client: client, store: LocalStore(file: nil), version: "1")
        await model.loadAgent()
        async let first = model.latestThread()
        async let second = model.latestThread()
        #expect(try await [first, second] == ["t", "t"])
        #expect(made.withLock { $0 } == 1)
        #expect(model.threads.map(\.id) == ["t"])
        #expect(try await model.latestThread() == "t")
        #expect(made.withLock { $0 } == 1)
    }
}

extension JSONValue {
    static func decodeTurn(_ value: JSONValue) throws -> TurnEvent { try value.decoded(as: TurnEvent.self) }
}
