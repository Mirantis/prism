import Foundation
import Testing

@testable import PrismRuntime

@Suite struct ChatSocketTests {
    static func timing(_ change: (inout ChatSocket.Timing) -> Void = { _ in }) -> ChatSocket.Timing {
        var timing = ChatSocket.Timing()
        timing.firstRetry = .milliseconds(2)
        change(&timing)
        return timing
    }

    func socket(_ transport: ScriptedTransport, _ timing: ChatSocket.Timing = timing()) -> ChatSocket {
        ChatSocket(url: URL(string: "ws://test/api/ws")!, version: "1", transport: transport, timing: timing)
    }

    @Test func replaysTheRecordedSession() async throws {
        let session = try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: Fixtures.url("v2-session.json")))
        let frames = session["log"]!.array!.filter { $0["client"]?.string == "web" && $0["direction"]?.string == "received" }
        let transport = ScriptedTransport()
        let socket = socket(transport)
        await socket.start()
        let link = try await transport.link(0)
        for frame in frames { if let body = frame["frame"], body["type"]?.string != "ack" { link.say(body) } }
        var texts: [String] = []
        var idle = 0
        let expected = frames.filter { $0["frame"]?["type"]?.string == "message" }.count
        for await event in socket.events {
            if case .message(let message) = event { texts.append(message.content) }
            if case .turn(let turn) = event, turn.state == .idle { idle += 1 }
            if texts.count == expected, idle > 0 { break }
        }
        #expect(texts.contains("Reply with exactly: pong"))
        #expect(texts.count == expected)
        await socket.stop()
    }

    @Test func resumesFromTheLastEventAfterALostConnection() async throws {
        let transport = ScriptedTransport()
        let socket = socket(transport)
        await socket.start()
        let first = try await transport.link(0)
        #expect(try await first.sent("hello")["payload"]?["resume"] == nil)
        first.welcome(seq: 7)
        first.say(["type": "turn", "seq": 8, "payload": ["threadId": "t", "state": "running"]])
        for await event in socket.events { if case .turn = event { break } }
        first.end(1006)
        let hello = try await transport.link(1).sent("hello")
        #expect(hello["payload"]?["resume"] == ["streamId": "s1", "seq": 8])
        await socket.stop()
    }

    @Test func aGapReconnects() async throws {
        let transport = ScriptedTransport()
        let socket = socket(transport)
        await socket.start()
        let first = try await transport.link(0)
        first.welcome(seq: 1)
        first.say(["type": "turn", "seq": 3, "payload": ["threadId": "t", "state": "running"]])
        let hello = try await transport.link(1).sent("hello")
        #expect(hello["payload"]?["resume"]?["seq"] == 1)
        await socket.stop()
    }

    @Test func aSilentConnectionIsReplaced() async throws {
        let transport = ScriptedTransport()
        let socket = socket(transport, Self.timing { $0.ping = .milliseconds(5); $0.pong = .milliseconds(20) })
        await socket.start()
        try await transport.link(0).welcome()
        _ = try await transport.link(1)
        await socket.stop()
    }

    @Test func anotherProtocolVersionStopsTheClientUntilSomebodyReconnects() async throws {
        let transport = ScriptedTransport()
        let socket = socket(transport)
        await socket.start()
        try await transport.link(0).end(4426)
        var last: ConnectionStatus?
        for await event in socket.events {
            if case .status(let status) = event { last = status }
            if last == .unsupported { break }
        }
        #expect(last == .unsupported)
        await socket.probe()
        try await Task.sleep(for: .milliseconds(50))
        #expect(transport.count == 1)
        await socket.reconnectNow()
        try await transport.link(1).welcome()
        for await event in socket.events { if case .status(.connected) = event { break } }
        await socket.stop()
    }

    @Test func aRefusedMessageKeepsItsIdAndReason() async throws {
        let transport = ScriptedTransport()
        let socket = socket(transport)
        await socket.start()
        let link = try await transport.link(0)
        link.welcome()
        for await event in socket.events { if case .welcome = event { break } }
        await socket.send(Message(id: "m1", threadId: "t", role: .user, content: "Hi"))
        let request = try await link.sent("send")
        #expect(request["payload"]?["message"]?["id"] == "m1")
        link.say(["type": "nack", "re": request["id"]!, "payload": ["code": "refused", "message": "Office hours only"]])
        for await event in socket.events {
            guard case .refused(let id, let nack) = event else { continue }
            #expect(id == "m1")
            #expect(nack.explanation == "Office hours only")
            break
        }
        await socket.stop()
    }
}
