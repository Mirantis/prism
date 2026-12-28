import Foundation

/// Sound for tests and background runs: in place of the microphone, a tone of one second and then a pause to listen. It plays nothing.
public final class TestAudioPath: AudioPath, @unchecked Sendable {
    private let lock = NSLock()
    private var timer: Task<Void, Never>?

    public init() {}

    public func start(rate: Double, onAudio: @escaping @Sendable (Data) -> Void, onLevel: @escaping @Sendable (Float) -> Void, onLost: @escaping @Sendable () -> Void) async throws {
        let count = Int(rate / 50)
        let samples = (0..<count).map { Int16(3000 * sin(Double($0) * 2 * .pi * 400 / rate)) }
        let tone = samples.withUnsafeBufferPointer { Data(buffer: $0) }
        let silence = Data(count: tone.count)
        let task = Task {
            for step in 0... {
                guard !Task.isCancelled else { return }
                let sound = step % 300 < 50 ? tone : silence
                onAudio(sound)
                onLevel(Loudness.of(sound))
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
        lock.withLock { timer = task }
    }

    public func play(_ audio: Data) {}
    public func clear() {}
    public func stop() { lock.withLock { timer?.cancel() } }
}
