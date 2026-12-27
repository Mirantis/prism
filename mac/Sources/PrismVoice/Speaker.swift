import AVFoundation

/// Plays the sound of a computer. It uses no microphone.
public final class Speaker: @unchecked Sendable {
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let queue = DispatchQueue(label: "speaker", qos: .userInteractive)
    private let format: AVAudioFormat
    private var waiting = 0

    /// 16-bit samples of one channel.
    public init?(rate: Double) {
        guard let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false) else { return nil }
        self.format = format
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: format)
    }

    public func play(_ audio: Data) {
        queue.async { [self] in
            if !engine.isRunning {
                guard (try? engine.start()) != nil else { return }
                player.play()
            }
            // Sound that waits longer than half a second is behind the picture.
            guard waiting < Int(format.sampleRate / 2), let buffer = Self.buffer(audio, format) else { return }
            let count = Int(buffer.frameLength)
            waiting += count
            player.scheduleBuffer(buffer, completionCallbackType: .dataConsumed) { [weak self] _ in
                guard let self else { return }
                queue.async { self.waiting -= count }
            }
        }
    }

    public func stop() {
        queue.async { [self] in
            player.stop()
            engine.stop()
        }
    }

    static func buffer(_ audio: Data, _ format: AVAudioFormat) -> AVAudioPCMBuffer? {
        guard audio.count > 1, let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(audio.count / 2)), let out = buffer.floatChannelData else { return nil }
        buffer.frameLength = buffer.frameCapacity
        audio.withUnsafeBytes { bytes in
            for index in 0..<Int(buffer.frameLength) { out[0][index] = Float(Int16(littleEndian: bytes.loadUnaligned(fromByteOffset: index * 2, as: Int16.self))) / 32768 }
        }
        return buffer
    }
}
