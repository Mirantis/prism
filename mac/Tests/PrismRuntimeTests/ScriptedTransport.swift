import Foundation
import PrismRuntime
import Synchronization

/// A runtime that a test plays by hand: it reads what the client sent and says what the runtime answers.
final class ScriptedTransport: SocketTransport {
    private let links = Mutex<[ScriptedLink]>([])

    func open(_ url: URL) -> any SocketLink {
        let link = ScriptedLink()
        links.withLock { $0.append(link) }
        return link
    }

    func link(_ index: Int) async throws -> ScriptedLink {
        for _ in 0..<2000 {
            if let link = links.withLock({ $0.count > index ? $0[index] : nil }) { return link }
            try await Task.sleep(for: .milliseconds(1))
        }
        throw Timeout()
    }

    var count: Int { links.withLock(\.count) }

    struct Timeout: Error {}
}

final class ScriptedLink: SocketLink {
    private struct Closed: Error {}
    private let inbound: AsyncStream<SocketFrame>
    private let deliver: AsyncStream<SocketFrame>.Continuation
    private let outbound = Mutex<[JSONValue]>([])
    private let code = Mutex(0)

    init() { (inbound, deliver) = AsyncStream.makeStream(of: SocketFrame.self) }

    func send(_ frame: SocketFrame) async throws {
        guard case .text(let text) = frame else { return }
        let value = try JSONDecoder().decode(JSONValue.self, from: Data(text.utf8))
        outbound.withLock { $0.append(value) }
    }

    func receive() async throws -> SocketFrame {
        for await frame in inbound { return frame }
        throw Closed()
    }

    func close() { deliver.finish() }
    var closeCode: Int { code.withLock { $0 } }

    func end(_ reason: Int) {
        code.withLock { $0 = reason }
        deliver.finish()
    }

    func say(_ frame: JSONValue) {
        deliver.yield(.text(String(decoding: try! JSONEncoder().encode(frame), as: UTF8.self)))
    }

    func sent(_ type: String, _ index: Int = 0) async throws -> JSONValue {
        for _ in 0..<2000 {
            let frames = outbound.withLock { $0.filter { $0["type"]?.string == type } }
            if frames.count > index { return frames[index] }
            try await Task.sleep(for: .milliseconds(1))
        }
        throw ScriptedTransport.Timeout()
    }

    func welcome(seq: Int = 0, resumed: Bool = false, stream: String = "s1") {
        say([
            "type": "welcome",
            "payload": [
                "protocol": 2, "streamId": .string(stream), "seq": .number(Double(seq)), "resumed": .bool(resumed),
                "you": ["id": "ada", "name": "Ada"], "threadMode": "multi", "snapshot": ["turns": [], "computer": [:]],
            ],
        ])
    }
}
