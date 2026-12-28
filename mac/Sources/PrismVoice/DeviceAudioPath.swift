import AVFoundation
import Foundation

/// The microphone and the speaker, with macOS's own echo cancellation.
public final class DeviceAudioPath: AudioPath, @unchecked Sendable {
    private let microphone: String
    private let speaker: String
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let queue = DispatchQueue(label: "voice-audio", qos: .userInteractive)
    private struct Request {
        let rate: Double
        let onAudio: @Sendable (Data) -> Void
        let onLevel: @Sendable (Float) -> Void
        let onLost: @Sendable () -> Void
    }
    /// What `start` asked for, until `stop`.
    private var request: Request?
    private var format: AVAudioFormat?
    private var pending = Data()
    private var observer: (any NSObjectProtocol)?

    /// Empty names follow the Mac's own choice.
    public init(microphone: String = "", speaker: String = "") {
        self.microphone = microphone
        self.speaker = speaker
    }

    public func start(rate: Double, onAudio: @escaping @Sendable (Data) -> Void, onLevel: @escaping @Sendable (Float) -> Void, onLost: @escaping @Sendable () -> Void) async throws {
        guard await AVCaptureDevice.requestAccess(for: .audio) else { throw AudioProblem.microphoneBlocked }
        let request = Request(rate: rate, onAudio: onAudio, onLevel: onLevel, onLost: onLost)
        try queue.sync {
            try? engine.inputNode.setVoiceProcessingEnabled(true)
            engine.attach(player)
            try open(request)
            self.request = request
            // The engine stops when a device comes or goes, such as a headset.
            observer = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil) { [weak self] _ in
                guard let self else { return }
                queue.async { self.reopen() }
            }
        }
    }

    /// Goes on with the devices that are there now, which can have another sample rate.
    private func reopen() {
        guard let request, !engine.isRunning else { return }
        engine.inputNode.removeTap(onBus: 0)
        player.stop()
        do { try open(request) } catch { request.onLost() }
    }

    private func open(_ request: Request) throws {
        let (rate, onAudio, onLevel) = (request.rate, request.onAudio, request.onLevel)
        let input = engine.inputNode
        let devices = AudioDevices.current()
        use(devices.inputs.first { $0.id == microphone }, for: input.audioUnit)
        use(devices.outputs.first { $0.id == speaker }, for: engine.outputNode.audioUnit)
        guard let wire = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: rate, channels: 1, interleaved: true),
              let playing = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false)
        else { throw AudioProblem.noMicrophone }
        let source = input.outputFormat(forBus: 0)
        guard source.sampleRate > 0, source.channelCount > 0, let mono = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: source.sampleRate, channels: 1, interleaved: false),
              let converter = AVAudioConverter(from: mono, to: wire)
        else { throw AudioProblem.noMicrophone }
        format = playing
        pending = Data()
        let part = Int(rate / 50) * 2
        input.installTap(onBus: 0, bufferSize: AVAudioFrameCount(source.sampleRate / 50), format: source) { [weak self] buffer, _ in
            guard let self, let audio = Self.convert(buffer, mono, converter, wire) else { return }
            queue.async {
                self.pending.append(audio)
                while self.pending.count >= part {
                    let frame = Data(self.pending.prefix(part))
                    self.pending.removeFirst(part)
                    onAudio(frame)
                    onLevel(Loudness.of(frame))
                }
            }
        }
        engine.connect(player, to: engine.mainMixerNode, format: playing)
        engine.prepare()
        try engine.start()
        player.play()
    }

    private func use(_ device: AudioDevice?, for unit: AudioUnit?) {
        guard let device, let unit else { return }
        var number = device.number
        AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &number, UInt32(MemoryLayout<AudioDeviceID>.size))
    }

    /// Voice processing can give several channels. The first is the clean voice.
    private static func convert(_ buffer: AVAudioPCMBuffer, _ mono: AVAudioFormat, _ converter: AVAudioConverter, _ wire: AVAudioFormat) -> Data? {
        guard let first = AVAudioPCMBuffer(pcmFormat: mono, frameCapacity: buffer.frameLength), let from = buffer.floatChannelData, let to = first.floatChannelData else { return nil }
        first.frameLength = buffer.frameLength
        to[0].update(from: from[0], count: Int(buffer.frameLength))
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * wire.sampleRate / mono.sampleRate) + 16
        guard let output = AVAudioPCMBuffer(pcmFormat: wire, frameCapacity: capacity) else { return nil }
        nonisolated(unsafe) var isUsed = false
        nonisolated(unsafe) let source = first
        var error: NSError?
        converter.convert(to: output, error: &error) { _, status in
            status.pointee = isUsed ? .noDataNow : .haveData
            defer { isUsed = true }
            return isUsed ? nil : source
        }
        guard error == nil, output.frameLength > 0, let samples = output.int16ChannelData else { return nil }
        return Data(bytes: samples[0], count: Int(output.frameLength) * 2)
    }

    public func play(_ audio: Data) {
        queue.async { [self] in
            guard engine.isRunning, let format, let buffer = Speaker.buffer(audio, format) else { return }
            player.scheduleBuffer(buffer)
        }
    }

    public func clear() {
        queue.async { [self] in
            player.stop()
            if engine.isRunning { player.play() }
        }
    }

    public func stop() {
        queue.sync {
            request = nil
            if let observer { NotificationCenter.default.removeObserver(observer) }
            engine.inputNode.removeTap(onBus: 0)
            player.stop()
            engine.stop()
        }
    }
}
