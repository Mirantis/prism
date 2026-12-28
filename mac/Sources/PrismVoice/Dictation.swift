import Foundation
import Observation
import PrismRuntime

/// Speech that becomes text in the composer.
@MainActor
@Observable
public final class Dictation {
    public enum Status: Sendable { case idle, starting, recording, transcribing }

    public private(set) var status = Status.idle
    public private(set) var error: String?
    public private(set) var startedAt: Date?
    /// The loudness of the last moments, newest last.
    public private(set) var levels = [Float](repeating: 0, count: 48)
    @ObservationIgnored private var path: (any AudioPath)?
    @ObservationIgnored private var sending: AsyncStream<Data>.Continuation?
    /// Sends the recorded audio. It ends after the last part.
    @ObservationIgnored private var delivery: Task<Void, Never>?
    @ObservationIgnored private weak var connection: (any VoiceConnection)?
    @ObservationIgnored private var done: (String) -> Void = { _ in }
    @ObservationIgnored private var limit: Task<Void, Never>?
    @ObservationIgnored private var parts = 0
    @ObservationIgnored private var peak: Float = 0

    public init() {}

    public func start(on connection: any VoiceConnection, path: any AudioPath, done: @escaping (String) -> Void) async {
        guard status == .idle else { return }
        (self.connection, self.path, self.done, error, status) = (connection, path, done, nil, .starting)
        let (stream, sending) = AsyncStream.makeStream(of: Data.self)
        self.sending = sending
        do {
            try await path.start(rate: 24_000) { sending.yield($0) } onLevel: { [weak self] level in
                Task { @MainActor in self?.heard(level) }
            } onLost: { [weak self, weak path] in
                Task { @MainActor in if let path { await self?.deviceLost(path) } }
            }
        } catch { return end(error.localizedDescription) }
        guard status == .starting else { return path.stop() }
        guard await connection.startDictation() else { return end("Not connected to the agent right now.") }
        status = .recording
        startedAt = Date()
        delivery = Task { for await audio in stream { await connection.sendAudio(audio) } }
    }

    /// Ends the recording and waits for its text.
    public func finish() async {
        guard status == .recording else { return }
        path?.stop()
        sending?.finish()
        status = .transcribing
        limit = Task { [weak self] in
            try? await Task.sleep(for: .seconds(35))
            if !Task.isCancelled { self?.end("The text did not arrive. Try again.") }
        }
        // The runtime drops audio that comes after the commit.
        await delivery?.value
        guard status == .transcribing else { return }
        await connection?.stopDictation(commit: true)
    }

    public func cancel() async {
        guard status != .idle else { return }
        end(nil)
        await connection?.stopDictation(commit: false)
    }

    public func handle(_ event: DictationEvent) {
        guard status == .recording || status == .transcribing else { return }
        switch event {
        case .ready, .delta: break
        case .result(let text):
            let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
            end(words.isEmpty ? "No speech was heard." : nil)
            if !words.isEmpty { done(words) }
        case .failed(let message): end(message)
        }
    }

    /// What was said until then still becomes text.
    private func deviceLost(_ lost: any AudioPath) async { if path === lost { await finish() } }

    public func connectionLost() { if status != .idle { end("The connection dropped, so the dictation ended.") } }

    /// One bar for each 60 ms.
    private func heard(_ level: Float) {
        guard status == .recording else { return }
        peak = max(peak, level)
        parts += 1
        guard parts % 3 == 0 else { return }
        levels = levels.dropFirst() + [peak]
        peak = 0
    }

    private func end(_ message: String?) {
        limit?.cancel()
        path?.stop()
        sending?.finish()
        (path, sending, delivery, limit, status, startedAt, error) = (nil, nil, nil, nil, .idle, nil, message)
        levels = levels.map { _ in 0 }
    }
}
