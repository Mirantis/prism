import Foundation

public struct RuntimeError: Error, LocalizedError, Sendable {
    public let status: Int
    public let message: String
    public let fieldErrors: [String: String]
    public let body: JSONValue?

    public init(status: Int = 0, message: String, fieldErrors: [String: String] = [:], body: JSONValue? = nil) {
        self.status = status
        self.message = message
        self.fieldErrors = fieldErrors
        self.body = body
    }

    public var errorDescription: String? { message }
    public var isMissing: Bool { status == 404 }
    public var isConflict: Bool { status == 409 }
    /// The rules that an extension's page or a workflow broke.
    public var issues: [String] { body?["issues"]?.array?.compactMap(\.string) ?? [] }
}

/// The runtime's REST API. Requests go straight to the runtime, past any HTTP proxy set for the internet.
public struct RuntimeClient: Sendable {
    public let baseURL: URL
    let session: URLSession

    public init(baseURL: URL, session: URLSession = RuntimeClient.directSession) {
        self.baseURL = baseURL
        self.session = session
    }

    public static let directSession: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.connectionProxyDictionary = [:]
        configuration.timeoutIntervalForRequest = 60
        configuration.waitsForConnectivity = false
        configuration.httpMaximumConnectionsPerHost = 8
        return URLSession(configuration: configuration)
    }()

    public func url(_ path: String, _ query: [String: String?] = [:]) -> URL {
        var parts = URLComponents(url: baseURL, resolvingAgainstBaseURL: false)!
        parts.percentEncodedPath = (parts.percentEncodedPath.hasSuffix("/") ? String(parts.percentEncodedPath.dropLast()) : parts.percentEncodedPath) + path
        let items = query.compactMap { key, value in value.map { URLQueryItem(name: key, value: $0) } }.sorted { $0.name < $1.name }
        if !items.isEmpty { parts.queryItems = items }
        return parts.url!
    }

    public func webSocketURL(_ path: String, _ query: [String: String?] = [:]) -> URL {
        var parts = URLComponents(url: url(path, query), resolvingAgainstBaseURL: false)!
        parts.scheme = parts.scheme == "https" ? "wss" : "ws"
        return parts.url!
    }

    public static func escaped(_ part: String) -> String {
        part.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~"))) ?? part
    }

    /// Sends a request and gives the answer's bytes, or throws the runtime's own error text.
    @concurrent
    public func data(_ method: String, _ path: String, query: [String: String?] = [:], body: Data? = nil,
                     contentType: String = "application/json", timeout: TimeInterval? = nil) async throws -> Data {
        var request = URLRequest(url: url(path, query))
        request.httpMethod = method
        if let timeout { request.timeoutInterval = timeout }
        if let body {
            request.httpBody = body
            request.setValue(contentType, forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await session.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw Self.error(status: status, data: data) }
        return data
    }

    static func error(status: Int, data: Data) -> RuntimeError {
        let body = try? JSONDecoder().decode(JSONValue.self, from: data)
        let plain = String(decoding: data.prefix(300), as: UTF8.self)
        let fallback = "The runtime answered \(status)" + (body == nil && !plain.isEmpty ? ": \(plain)" : ".")
        let fields = body?["fieldErrors"]?.object?.compactMapValues(\.string) ?? [:]
        return RuntimeError(status: status, message: body?["error"]?.string ?? fallback, fieldErrors: fields, body: body)
    }

    @concurrent
    func call<T: Decodable & Sendable>(_ method: String = "GET", _ path: String, query: [String: String?] = [:],
                                       body: JSONValue? = nil) async throws -> T {
        let answer = try await data(method, path, query: query, body: try body.map { try Wire.encoder().encode($0) })
        return try Wire.decoder().decode(T.self, from: answer)
    }

    @concurrent
    func run(_ method: String, _ path: String, query: [String: String?] = [:], body: JSONValue? = nil) async throws {
        _ = try await data(method, path, query: query, body: try body.map { try Wire.encoder().encode($0) })
    }

    @concurrent
    func upload<T: Decodable & Sendable>(_ path: String, file: Data, name: String, type: String, fields: [String: String] = [:])
        async throws -> T {
        let boundary = "prism-" + UUID().uuidString
        var body = Data()
        for (key, value) in fields {
            body.append(Data("--\(boundary)\r\nContent-Disposition: form-data; name=\"\(key)\"\r\n\r\n\(value)\r\n".utf8))
        }
        let safeName = name.replacing("\"", with: "%22").replacing("\r", with: " ").replacing("\n", with: " ")
        body.append(Data("--\(boundary)\r\nContent-Disposition: form-data; name=\"file\"; filename=\"\(safeName)\"\r\nContent-Type: \(type)\r\n\r\n".utf8))
        body.append(file)
        body.append(Data("\r\n--\(boundary)--\r\n".utf8))
        let answer = try await data("POST", path, body: body, contentType: "multipart/form-data; boundary=\(boundary)")
        return try Wire.decoder().decode(T.self, from: answer)
    }
}
