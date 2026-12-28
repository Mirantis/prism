import Observation
import PrismChat
import PrismRuntime
import PrismVoice

extension ChatModel: VoiceConnection {}

/// The one voice chat and the one dictation that the app can have.
@MainActor
@Observable
final class VoiceCenter {
    let call = VoiceCall()
    let dictation = Dictation()
    /// Who the dictation is for, and the draft that its words go to once the person left that conversation.
    @ObservationIgnored private var target: (composer: ComposerModel, draft: ComposerModel.Place?)?
    @ObservationIgnored private unowned let app: AppModel

    init(app: AppModel) { self.app = app }

    /// A background run never opens the microphone.
    private var path: any AudioPath {
        app.options.isBackground ? TestAudioPath() : DeviceAudioPath(microphone: app.settings[Settings.microphone], speaker: app.settings[Settings.speaker])
    }

    var isBusy: Bool { call.status != .idle || dictation.status != .idle }

    func toggleCall(thread: String?, computer: Bool = false) {
        if call.status != .idle {
            Task { await call.stop() }
        } else if dictation.status == .idle {
            Task { await call.start(thread: thread, computer: computer, on: app.chat, path: path) }
        }
    }

    func toggleDictation(into composer: ComposerModel) {
        switch dictation.status {
        case .recording: Task { await dictation.finish() }
        case .idle where call.status == .idle:
            target = (composer, nil)
            Task { [weak self, dictation, path, chat = app.chat] in await dictation.start(on: chat, path: path) { self?.write($0) } }
        default: break
        }
    }

    private func write(_ words: String) {
        guard let (composer, draft) = target else { return }
        target = nil
        if let draft { composer.add(words, to: draft) } else { composer.insert(words) }
    }

    /// The conversation or the window of a composer goes away. Its dictation ends, and the words go to the draft that it started in.
    func leave(_ composer: ComposerModel) {
        guard dictation.status != .idle, target?.composer === composer, target?.draft == nil else { return }
        target?.draft = composer.place
        switch dictation.status {
        case .starting: Task { await dictation.cancel() }
        case .recording: Task { await dictation.finish() }
        case .idle, .transcribing: break
        }
    }

    /// Ends the call of a conversation that no window shows any more.
    func endCall(in thread: String?) {
        guard call.status != .idle, let thread, call.thread == thread, !app.windows.contains(where: { $0.model.thread == thread }) else { return }
        Task { await call.stop() }
    }

    /// True while a call or a dictation belongs to what this window shows.
    func isUsed(by window: WindowModel) -> Bool {
        window.isStartingCall || call.status != .idle && call.thread != nil && call.thread == window.thread || dictation.status != .idle && target?.composer === window.composer
    }

    func handle(_ moment: ChatModel.Moment) {
        switch moment {
        case .voice(let event): call.handle(event)
        case .dictation(let event): dictation.handle(event)
        case .audio(let audio): call.play(audio)
        default: break
        }
    }

    func connectionLost() {
        call.connectionLost()
        dictation.connectionLost()
    }
}
