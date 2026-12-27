import Foundation

public enum SocketFrame: Sendable, Equatable {
    case text(String)
    case data(Data)
}

/// One open connection. `receive` throws when it closes, and `closeCode` then has the reason.
public protocol SocketLink: Sendable {
    func send(_ frame: SocketFrame) async throws
    func receive() async throws -> SocketFrame
    func close()
    var closeCode: Int { get }
}

public protocol SocketTransport: Sendable {
    func open(_ url: URL) -> any SocketLink
}

public struct URLSessionTransport: SocketTransport {
    let session: URLSession
    public init(session: URLSession = RuntimeClient.directSession) { self.session = session }

    public func open(_ url: URL) -> any SocketLink {
        let task = session.webSocketTask(with: url)
        task.maximumMessageSize = 32 << 20
        task.resume()
        return Link(task: task)
    }

    private struct Link: SocketLink {
        let task: URLSessionWebSocketTask

        func send(_ frame: SocketFrame) async throws {
            switch frame {
            case .text(let text): try await task.send(.string(text))
            case .data(let data): try await task.send(.data(data))
            }
        }

        func receive() async throws -> SocketFrame {
            switch try await task.receive() {
            case .string(let text): .text(text)
            case .data(let data): .data(data)
            @unknown default: .data(Data())
            }
        }

        func close() { task.cancel(with: .normalClosure, reason: nil) }
        var closeCode: Int { task.closeCode.rawValue }
    }
}
