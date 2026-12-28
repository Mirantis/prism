import Foundation
import Observation
import PrismRuntime

/// What a call or a dictation needs from the connection to the runtime.
@MainActor
public protocol VoiceConnection: AnyObject {
    func startVoice(_ options: VoiceOptions) async -> Bool
    func stopVoice() async
    func startDictation() async -> Bool
    func stopDictation(commit: Bool) async
    func sendAudio(_ audio: Data) async
}

/// A voice chat. The runtime allows one at a time.
@MainActor
@Observable
public final class VoiceCall {
    public enum Status: Sendable { case idle, starting, live }

    public private(set) var status = Status.idle
    public private(set) var thread: String?
    /// True for a call about the agent's computer. Only such a call takes a recording of the person's screen.
    public private(set) var isAboutComputer = false
    public private(set) var error: String?
    public private(set) var level: Float = 0
    public private(set) var startedAt: Date?
    public private(set) var captions: [String: (text: String, heard: Int?)] = [:]
    public var isMuted = false
    /// The microphone goes to a screen recording, whatever `isMuted` was. The agent hears it with the recording.
    public private(set) var isNarrating = false
    @ObservationIgnored private var path: (any AudioPath)?
    @ObservationIgnored private var sending: AsyncStream<Data>.Continuation?
    @ObservationIgnored private weak var connection: (any VoiceConnection)?
    /// The runtime gives a call about its computer the sound of a meeting, which has a higher rate.
    private var rate: Double { isAboutComputer ? 48_000 : 24_000 }

    public init() {}

    /// With `computer`, the call is about the agent's computer, and the microphone starts muted.
    public func start(thread: String?, computer: Bool = false, on connection: any VoiceConnection, path: any AudioPath) async {
        guard status == .idle else { return }
        (self.connection, self.thread, self.path, error, isMuted, captions, isAboutComputer) = (connection, thread, path, nil, computer, [:], computer)
        status = .starting
        let (stream, sending) = AsyncStream.makeStream(of: Data.self, bufferingPolicy: .bufferingNewest(50))
        self.sending = sending
        do {
            try await path.start(rate: rate) { sending.yield($0) } onLevel: { [weak self] level in
                Task { @MainActor in self?.heard(level) }
            } onLost: { [weak self, weak path] in
                Task { @MainActor in if let path { await self?.deviceLost(path) } }
            }
        } catch { return end(error.localizedDescription) }
        // The person ended the call while macOS asked for the microphone.
        guard status == .starting else { return path.stop() }
        guard await connection.startVoice(VoiceOptions(threadId: thread, computer: computer ? true : nil)) else { return end("Not connected to the agent right now.") }
        Task { [weak self] in
            for await audio in stream {
                guard let self, self.status != .idle else { return }
                if !self.isMuted || self.isNarrating { await connection.sendAudio(audio) }
            }
        }
    }

    public func stop() async {
        guard status != .idle else { return }
        end(nil)
        await connection?.stopVoice()
    }

    public func narrate(_ isOn: Bool) { isNarrating = isOn && status != .idle }

    public func play(_ audio: Data) { if status != .idle { path?.play(audio) } }

    public func handle(_ event: VoiceEvent) {
        guard status != .idle else { return }
        switch event {
        case .ready(let format):
            guard format.encoding == "pcm16", format.sampleRate == rate, format.channels == 1 else {
                end("The agent offered sound that this app can’t play.")
                Task { await connection?.stopVoice() }
                return
            }
        case .live:
            status = .live
            startedAt = startedAt ?? Date()
        case .ended: end(nil)
        case .clear: path?.clear()
        case .caption(let role, let text, let heard): captions[role] = text.isEmpty ? nil : (text, heard)
        case .failed(let message): end(message)
        }
    }

    public func connectionLost() { if status != .idle { end("The connection dropped, so the call ended.") } }

    private func deviceLost(_ lost: any AudioPath) async {
        guard path === lost else { return }
        end(AudioProblem.deviceLost.localizedDescription)
        await connection?.stopVoice()
    }

    private func heard(_ next: Float) { if status != .idle { level = isMuted && !isNarrating ? 0 : max(next, level * 0.8) } }

    private func end(_ message: String?) {
        path?.stop()
        sending?.finish()
        (path, sending, status, startedAt, captions, level, error, isNarrating) = (nil, nil, .idle, nil, [:], 0, message, false)
    }
}
