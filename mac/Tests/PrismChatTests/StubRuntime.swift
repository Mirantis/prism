import Foundation
import PrismRuntime
import Synchronization

/// Answers REST calls in a test. A handler gets the method and path and returns a status and a body.
final class StubRuntime: URLProtocol {
    typealias Handler = @Sendable (_ method: String, _ path: String, _ query: [String: String], _ body: JSONValue?) -> (Int, JSONValue)
    private static let handlers = Mutex<[String: Handler]>([:])

    static func client(_ handler: @escaping Handler) -> RuntimeClient {
        let host = UUID().uuidString.lowercased() + ".test"
        handlers.withLock { $0[host] = handler }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [StubRuntime.self]
        return RuntimeClient(baseURL: URL(string: "http://\(host)")!, session: URLSession(configuration: configuration))
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let url = request.url!
        let handler = Self.handlers.withLock { $0[url.host()!] }!
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let body = request.httpBodyStream.map(Self.read).flatMap { try? JSONDecoder().decode(JSONValue.self, from: $0) }
        let (status, answer) = handler(request.httpMethod!, url.path(), Dictionary(items.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { $1 }), body)
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil)!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: try! JSONEncoder().encode(answer))
        client?.urlProtocolDidFinishLoading(self)
    }

    private static func read(_ stream: InputStream) -> Data {
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while case let count = stream.read(&buffer, maxLength: buffer.count), count > 0 { data.append(contentsOf: buffer[..<count]) }
        return data
    }
}
