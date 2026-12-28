import Foundation

/// The chat socket, version 2 of `docs/websocket-protocol.md`. It keeps the cursor, resumes after a lost
/// connection, and delivers decoded events in stream order.
public actor ChatSocket {
    public struct Timing: Sendable {
        public var ping: Duration = .seconds(25)
        public var pong: Duration = .seconds(10)
        public var stable: Duration = .seconds(30)
        public var firstRetry: Duration = .milliseconds(500)
        public var longestRetry: Duration = .seconds(30)
        public init() {}
    }

    private enum Ending { case lost, replaced, unsupported }

    public nonisolated let events: AsyncStream<SocketEvent>
    private let output: AsyncStream<SocketEvent>.Continuation
    private let url: URL
    private let version: String
    private let transport: any SocketTransport
    private let timing: Timing
    private let decoder = Wire.decoder()

    private var loop: Task<Void, Never>?
    private var retry: Task<Void, Never>?
    private var link: (any SocketLink)?
    private var isReady = false
    private var isUnsupported = false
    private var cursor: (streamId: String, seq: Int)?
    private var attempts = 0
    private var requests = 0
    private var sends: [String: String] = [:]
    private var awaitedPong: String?

    public init(url: URL, version: String, transport: any SocketTransport = URLSessionTransport(), timing: Timing = Timing()) {
        self.url = url
        self.version = version
        self.transport = transport
        self.timing = timing
        (events, output) = AsyncStream.makeStream(of: SocketEvent.self)
    }

    deinit { output.finish() }

    // MARK: Connection

    public func start() {
        guard loop == nil else { return }
        loop = Task { await self.keepConnected() }
    }

    public func stop() {
        loop?.cancel()
        loop = nil
        retry?.cancel()
        link?.close()
        link = nil
        isReady = false
        output.yield(.status(.disconnected))
        output.finish()
    }

    /// Skips the wait before the next attempt. After `unsupported`, it connects again.
    public func reconnectNow() {
        endWait()
        guard isUnsupported else { return }
        isUnsupported = false
        loop = nil
        start()
    }

    private func endWait() {
        attempts = 0
        retry?.cancel()
    }

    /// Checks at once whether an open connection still answers.
    public func probe() {
        guard isReady, let link else { return endWait() }
        Task { await self.ping(link) }
    }

    private func keepConnected() async {
        while !Task.isCancelled {
            output.yield(.status(.connecting))
            let ending = await connect()
            if Task.isCancelled { return }
            if ending == .unsupported {
                // Only an update helps, so nothing connects until somebody asks for it.
                isUnsupported = true
                output.yield(.status(.unsupported))
                return
            }
            output.yield(.status(.disconnected))
            await waitForRetry()
        }
    }

    private func waitForRetry() async {
        let factor = pow(2, Double(min(attempts, 10)))
        let delay = min(timing.longestRetry, timing.firstRetry * factor) * Double.random(in: 0.5...1)
        attempts += 1
        let wait = Task<Void, Never> { try? await Task.sleep(for: delay) }
        retry = wait
        await wait.value
    }

    private func connect() async -> Ending {
        let link = transport.open(url)
        self.link = link
        sends = [:]
        awaitedPong = nil
        let stable = Task {
            try await Task.sleep(for: timing.stable)
            self.attempts = 0
        }
        var pings: Task<Void, Never>?
        defer {
            stable.cancel()
            pings?.cancel()
            link.close()
            isReady = false
            self.link = nil
        }
        do {
            try await link.send(.text(hello()))
            while !Task.isCancelled {
                switch try await link.receive() {
                case .data(let audio): output.yield(.audio(audio))
                case .text(let text):
                    let wasReady = isReady
                    if let ending = handle(text) { return ending }
                    if isReady, !wasReady { pings = Task { await self.keepPinging(link) } }
                }
            }
        } catch {
            switch link.closeCode {
            case 4426: return .unsupported
            case 4001: return .replaced
            default: break
            }
        }
        return .lost
    }

    private func keepPinging(_ link: any SocketLink) async {
        while !Task.isCancelled {
            try? await Task.sleep(for: timing.ping, tolerance: timing.ping * 0.2)
            if Task.isCancelled { return }
            await ping(link)
        }
    }

    private func ping(_ link: any SocketLink) async {
        let id = nextID("ping")
        awaitedPong = id
        do {
            try await link.send(.text(Self.frame("ping", id: id, payload: nil)))
            try await Task.sleep(for: timing.pong)
            if awaitedPong == id { link.close() }
        } catch is CancellationError {
        } catch { link.close() }
    }

    // MARK: Frames from the runtime

    private struct Envelope: Decodable {
        let type: String
        let seq: Int?
        let re: String?
    }
    private struct Body<Payload: Decodable>: Decodable { let payload: Payload }

    /// Returns how the connection ends when this frame ends it.
    private func handle(_ text: String) -> Ending? {
        let data = Data(text.utf8)
        guard let envelope = try? decoder.decode(Envelope.self, from: data) else { return nil }
        func payload<T: Decodable>(_ type: T.Type) -> T? { try? decoder.decode(Body<T>.self, from: data).payload }

        func deliver<T: Decodable>(_ type: T.Type, _ event: (T) -> SocketEvent) {
            if let value = payload(type) { output.yield(event(value)) }
        }

        if let seq = envelope.seq {
            guard let last = cursor?.seq, seq == last + 1 else { return .lost }
            cursor?.seq = seq
            switch envelope.type {
            case "message": deliver(Message.self) { .message($0) }
            case "turn": deliver(TurnEvent.self) { .turn($0) }
            case "thread": deliver(ThreadEvent.self) { .thread($0) }
            case "context": deliver(ContextUsage.self) { .context($0) }
            case "compaction": deliver(CompactionEvent.self) { .compaction($0) }
            case "computer": deliver(ComputerStatus.self) { .computer($0) }
            case "update": deliver(UpdateEvent.self) { .update($0) }
            case "page": deliver(PageEvent.self) { .page($0) }
            default: break
            }
            return nil
        }

        switch envelope.type {
        case "welcome":
            guard let welcome = payload(Welcome.self) else { return .lost }
            if !welcome.resumed { cursor = (welcome.streamId, welcome.seq) }
            isReady = true
            output.yield(.status(.connected))
            output.yield(.welcome(welcome))
        case "ack":
            if let re = envelope.re, let id = sends.removeValue(forKey: re), let ack = payload(SendAck.self) {
                output.yield(.sent(id: id, ack))
            }
        case "nack":
            guard let nack = payload(Nack.self) else { return nil }
            if nack.code == "protocol_unsupported" { return .unsupported }
            if let re = envelope.re, let id = sends.removeValue(forKey: re) { output.yield(.refused(id: id, nack)) }
        case "pong": if envelope.re == awaitedPong { awaitedPong = nil }
        case let type where type.hasPrefix("voice_"):
            if let event = Self.voice(type, payload(JSONValue.self) ?? [:]) { output.yield(.voice(event)) }
        case let type where type.hasPrefix("dictation_"):
            if let event = Self.dictation(type, payload(JSONValue.self) ?? [:]) { output.yield(.dictation(event)) }
        default: break
        }
        return nil
    }

    private static func voice(_ type: String, _ payload: JSONValue) -> VoiceEvent? {
        switch type {
        case "voice_hello": return (try? payload["format"]?.decoded(as: AudioFormat.self)).map { .ready($0) }
        case "voice_state":
            if payload["state"]?.string == "live" { return .live(hasDesktop: payload["desktop"]?.bool ?? false) }
            return payload["state"]?.string == "ended" ? .ended : nil
        case "voice_clear": return .clear
        case "voice_transcript":
            guard let role = payload["role"]?.string, let text = payload["text"]?.string else { return nil }
            return .caption(role: role, text: text, heard: payload["heard"]?.number.map(Int.init))
        case "voice_error": return .failed(payload["error"]?.string ?? "The voice chat could not run.")
        default: return nil
        }
    }

    private static func dictation(_ type: String, _ payload: JSONValue) -> DictationEvent? {
        switch type {
        case "dictation_hello": return (try? payload["format"]?.decoded(as: AudioFormat.self)).map { .ready($0) }
        case "dictation_delta": return payload["text"]?.string.map { .delta($0) }
        case "dictation_result": return payload["text"]?.string.map { .result($0) }
        case "dictation_error": return .failed(payload["error"]?.string ?? "The dictation could not be transcribed.")
        default: return nil
        }
    }

    // MARK: Requests

    /// Sends a message under its own id. The answer arrives as `.sent` or `.refused` with that id.
    @discardableResult
    public func send(_ message: Message) async -> Bool {
        let request = nextID("send")
        sends[request] = message.id
        return await write("send", id: request, payload: [
            "message": [
                "id": .string(message.id), "threadId": .string(message.threadId), "content": .string(message.content),
                "attachmentIds": .array((message.attachments ?? []).map { .string($0.id) }),
            ]
        ])
    }

    @discardableResult
    public func cancel(thread: String) async -> Bool { await write("cancel", payload: ["threadId": .string(thread)]) }
    @discardableResult
    public func startVoice(_ options: VoiceOptions) async -> Bool { await write("voice_start", payload: options.json) }
    public func stopVoice() async { await write("voice_stop", payload: [:]) }
    @discardableResult
    public func startDictation() async -> Bool { await write("dictation_start", payload: [:]) }
    public func stopDictation(commit: Bool) async { await write("dictation_stop", payload: ["commit": .bool(commit)]) }
    public func sendAudio(_ audio: Data) async {
        guard isReady, let link else { return }
        try? await link.send(.data(audio))
    }

    /// False when no connection is ready, so nothing was sent.
    @discardableResult
    private func write(_ type: String, id: String? = nil, payload: JSONValue) async -> Bool {
        guard isReady, let link else { return false }
        do {
            try await link.send(.text(Self.frame(type, id: id ?? nextID(type), payload: payload)))
            return true
        } catch { return false }
    }

    private func hello() -> String {
        var payload: [String: JSONValue] = ["protocol": 2, "client": ["name": "mac", "version": .string(version)]]
        if let cursor { payload["resume"] = ["streamId": .string(cursor.streamId), "seq": .number(Double(cursor.seq))] }
        return Self.frame("hello", id: nextID("hello"), payload: .object(payload))
    }

    private func nextID(_ prefix: String) -> String {
        requests += 1
        return "\(prefix)-\(requests)"
    }

    private static func frame(_ type: String, id: String, payload: JSONValue?) -> String {
        var fields: [String: JSONValue] = ["type": .string(type), "id": .string(id)]
        fields["payload"] = payload
        return String(decoding: (try? Wire.encoder().encode(JSONValue.object(fields))) ?? Data(), as: UTF8.self)
    }
}
