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
            Task { await dictation.start(on: app.chat, path: path) { composer.insert($0) } }
        default: break
        }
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
