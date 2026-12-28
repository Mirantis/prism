import Foundation
@testable import PrismRuntime
import Synchronization
import Testing

@testable import PrismVoice

@MainActor
private final class Connection: VoiceConnection {
    var isOnline = true
    var log: [String] = []
    var audio = Data()
    func startVoice(_ options: VoiceOptions) async -> Bool { log.append("start " + (options.threadId ?? "-")); return isOnline }
    func stopVoice() async { log.append("stop") }
    func startDictation() async -> Bool { log.append("dictate"); return isOnline }
    func stopDictation(commit: Bool) async { log.append(commit ? "commit" : "cancel") }
    func sendAudio(_ audio: Data) async {
        await Task.yield()
        self.audio += audio
        log.append("audio")
    }
}

private final class Path: AudioPath {
    struct State { var onAudio: (@Sendable (Data) -> Void)?; var onLost: (@Sendable () -> Void)?; var rate = 0.0; var played = Data(); var isRunning = false }
    struct Refused: LocalizedError { var errorDescription: String? { "No microphone." } }
    let state = Mutex(State())
    let isRefused: Bool
    init(isRefused: Bool = false) { self.isRefused = isRefused }

    func start(rate: Double, onAudio: @escaping @Sendable (Data) -> Void, onLevel: @escaping @Sendable (Float) -> Void, onLost: @escaping @Sendable () -> Void) async throws {
        if isRefused { throw Refused() }
        state.withLock { $0.onAudio = onAudio; $0.onLost = onLost; $0.rate = rate; $0.isRunning = true }
    }
    func play(_ audio: Data) { state.withLock { $0.played += audio } }
    func clear() { state.withLock { $0.played = Data() } }
    func stop() { state.withLock { $0.isRunning = false } }
    func speak(_ audio: Data) { state.withLock { $0.onAudio }?(audio) }
    func disconnect() { state.withLock { $0.onLost }?() }
    var rate: Double { state.withLock { $0.rate } }
    var isRunning: Bool { state.withLock { $0.isRunning } }
    var played: Data { state.withLock { $0.played } }
}

private let format = AudioFormat(encoding: "pcm16", sampleRate: 24_000, channels: 1)

@MainActor
private func until(_ condition: () -> Bool) async {
    for _ in 0..<500 where !condition() { try? await Task.sleep(for: .milliseconds(2)) }
}

@MainActor
@Suite struct VoiceTests {
    @Test func aCallPlaysAndSendsSoundUntilItStops() async {
        let (call, connection, path) = (VoiceCall(), Connection(), Path())
        await call.start(thread: "t", on: connection, path: path)
        call.handle(.ready(format))
        call.handle(.live(hasDesktop: false))
        #expect(call.status == .live)
        path.speak(Data([1, 2]))
        await until { !connection.audio.isEmpty }
        #expect(connection.audio == Data([1, 2]))
        call.play(Data([3]))
        #expect(path.played == Data([3]))
        call.handle(.clear)
        #expect(path.played.isEmpty)
        call.handle(.caption(role: "agent", text: "Hello", heard: 3))
        #expect(call.captions["agent"]?.text == "Hello")
        await call.stop()
        #expect(call.status == .idle && !path.isRunning && call.captions.isEmpty)
        #expect(connection.log == ["start t", "audio", "stop"])
    }

    @Test func aMutedCallSendsNothing() async {
        let (call, connection, path) = (VoiceCall(), Connection(), Path())
        await call.start(thread: nil, on: connection, path: path)
        call.isMuted = true
        path.speak(Data([1]))
        try? await Task.sleep(for: .milliseconds(30))
        #expect(connection.audio.isEmpty)
    }

    @Test func aRecordingHearsAMutedMicrophone() async {
        let (call, connection, path) = (VoiceCall(), Connection(), Path())
        await call.start(thread: nil, computer: true, on: connection, path: path)
        #expect(call.isMuted)
        call.narrate(true)
        path.speak(Data([7]))
        await until { !connection.audio.isEmpty }
        #expect(connection.audio == Data([7]))
        call.narrate(false)
        path.speak(Data([8]))
        try? await Task.sleep(for: .milliseconds(30))
        #expect(connection.audio == Data([7]))
        await call.stop()
        call.narrate(true)
        #expect(!call.isNarrating)
    }

    @Test func aCallAboutTheComputerHasTheRateOfAMeeting() async {
        let (call, path) = (VoiceCall(), Path())
        await call.start(thread: nil, computer: true, on: Connection(), path: path)
        #expect(path.rate == 48_000 && call.isAboutComputer)
        call.handle(.ready(AudioFormat(encoding: "pcm16", sampleRate: 48_000, channels: 1)))
        call.handle(.live(hasDesktop: true))
        #expect(call.status == .live && call.error == nil)
    }

    @Test func aDeviceThatGoesAwayEndsTheCall() async {
        let (call, connection, path) = (VoiceCall(), Connection(), Path())
        await call.start(thread: nil, on: connection, path: path)
        path.disconnect()
        await until { connection.log.last == "stop" }
        #expect(call.status == .idle && call.error != nil && !path.isRunning)
        await call.start(thread: nil, on: connection, path: Path())
        path.disconnect()
        try? await Task.sleep(for: .milliseconds(30))
        #expect(call.status == .starting)
    }

    @Test func theLastWordsGoOutBeforeTheCommit() async {
        let (dictation, connection, path) = (Dictation(), Connection(), Path())
        await dictation.start(on: connection, path: path) { _ in }
        for part in 0..<20 { path.speak(Data([UInt8(part)])) }
        await dictation.finish()
        #expect(connection.audio == Data(0..<20))
        #expect(connection.log.last == "commit")
    }

    @Test func aCallThatCannotGoOnSaysWhy() async {
        let refused = VoiceCall()
        await refused.start(thread: nil, on: Connection(), path: Path(isRefused: true))
        #expect(refused.status == .idle && refused.error == "No microphone.")

        let (offline, path) = (Connection(), Path())
        offline.isOnline = false
        let call = VoiceCall()
        await call.start(thread: nil, on: offline, path: path)
        #expect(call.error == "Not connected to the agent right now." && !path.isRunning)

        let (connection, lost) = (Connection(), VoiceCall())
        await lost.start(thread: nil, on: connection, path: Path())
        lost.connectionLost()
        #expect(lost.status == .idle && lost.error != nil)

        let unknown = VoiceCall()
        await unknown.start(thread: nil, on: connection, path: Path())
        unknown.handle(.ready(AudioFormat(encoding: "opus", sampleRate: 48_000, channels: 2)))
        #expect(unknown.status == .idle && unknown.error != nil)
    }

    @Test func dictationGivesItsText() async {
        let (dictation, connection, path) = (Dictation(), Connection(), Path())
        var text = ""
        await dictation.start(on: connection, path: path) { text = $0 }
        #expect(dictation.status == .recording)
        await dictation.finish()
        #expect(dictation.status == .transcribing && !path.isRunning)
        dictation.handle(.result("  Say hello. \n"))
        #expect(text == "Say hello." && dictation.status == .idle && dictation.error == nil)
        #expect(connection.log == ["dictate", "commit"])
    }

    @Test func dictationWithoutWordsOrCancelledGivesNothing() async {
        let (dictation, connection) = (Dictation(), Connection())
        var texts: [String] = []
        await dictation.start(on: connection, path: Path()) { texts.append($0) }
        dictation.handle(.result("  "))
        #expect(dictation.error == "No speech was heard.")
        await dictation.start(on: connection, path: Path()) { texts.append($0) }
        await dictation.cancel()
        dictation.handle(.result("Late"))
        #expect(texts.isEmpty && dictation.error == nil && dictation.status == .idle)
        #expect(connection.log.last == "cancel")
    }
}
