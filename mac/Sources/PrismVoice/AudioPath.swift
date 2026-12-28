import Foundation

/// Where a call's sound comes from and goes to. Audio is 16-bit samples of one channel.
public protocol AudioPath: AnyObject, Sendable {
    /// Starts to send the microphone, 20 ms at a time, and to play. `onLevel` gets the loudness of each part, 0 to 1.
    /// `onLost` tells that a device went away and no other one could take its place.
    func start(rate: Double, onAudio: @escaping @Sendable (Data) -> Void, onLevel: @escaping @Sendable (Float) -> Void, onLost: @escaping @Sendable () -> Void) async throws
    func play(_ audio: Data)
    /// Drops the sound that is not played yet.
    func clear()
    func stop()
}

public enum AudioProblem: LocalizedError {
    case microphoneBlocked, noMicrophone, deviceLost

    public var errorDescription: String? {
        switch self {
        case .microphoneBlocked: "Prism may not use the microphone. Allow it in System Settings, under Privacy & Security."
        case .noMicrophone: "The microphone could not be opened."
        case .deviceLost: "The microphone or the speaker was disconnected."
        }
    }
}

enum Loudness {
    static func of(_ audio: Data) -> Float {
        audio.withUnsafeBytes { bytes in
            let samples = bytes.bindMemory(to: Int16.self)
            guard !samples.isEmpty else { return 0 }
            let sum = samples.reduce(Float(0)) { $0 + pow(Float($1) / 32768, 2) }
            return min(1, sqrt(sum / Float(samples.count)) * 4)
        }
    }
}
