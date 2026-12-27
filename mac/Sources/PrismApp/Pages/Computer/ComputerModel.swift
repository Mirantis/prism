import Foundation
import Observation
import PrismComputer
import PrismRuntime
import PrismVoice

/// One computer as a person watches it: its screen and sound, who has control, and what they show the agent.
@MainActor @Observable final class ComputerModel {
    let app: AppModel
    let summary: ComputerSummary
    let isPanel: Bool
    let stream: ScreenStream
    let share = ScreenShare()
    private(set) var isBusy = false
    private(set) var problem: String?
    private(set) var hasSound = false
    /// The request for help that the person chose, when several wait.
    var chosenHelp: String?
    /// The request that control was taken for. Returning control answers it.
    @ObservationIgnored private var answering: String?
    /// What waited when the screen opened, until the chat's connection tells the next change.
    private var firstHelp: [ComputerHelp] = []
    @ObservationIgnored private var speaker: Speaker?
    /// Opens the computer in the whole window, where the person takes control. The panel is too small for it.
    @ObservationIgnored var enlarge: ((ComputerTakeover) -> Void)?

    init(app: AppModel, summary: ComputerSummary, isPanel: Bool) {
        (self.app, self.summary, self.isPanel) = (app, summary, isPanel)
        stream = ScreenStream(url: app.chat.client.webSocketURL("/api/computer", ["computer": summary.id, "quality": isPanel ? "preview" : nil]))
        stream.onRecording = { [weak self] in self?.app.voice.call.narrate(true) }
        share.onRecordingEnd = { [weak self] in self?.app.voice.call.narrate(false) }
    }

    var state: ComputerStatus? { stream.state }
    var isRemote: Bool { summary.kind == "remote" }
    var hasControl: Bool { stream.client != nil && state?.controller == stream.client }
    var canTakeControl: Bool { stream.client != nil && stream.hasPicture && !isTaken && !hasControl && !isBusy }
    var isTaken: Bool { state?.controller != nil && !hasControl }
    /// The chat's connection tells every request for help. The screen's connection tells none.
    var requests: [ComputerHelp] { (app.chat.computer?.help ?? firstHelp).filter { $0.status == "waiting" && $0.computer == summary.id } }
    var help: ComputerHelp? { requests.first { $0.id == chosenHelp } ?? requests.first }
    var thread: String? { state?.owner?.threadId ?? help?.threadId }
    var error: String? { problem ?? share.error ?? stream.message }

    func appear() {
        stream.start()
        Task { firstHelp = (try? await app.chat.client.computer(summary.id).help) ?? [] }
        // The page plays the computer's sound, and the panel beside a conversation starts without it.
        if !isPanel, !isRemote { setSound(true) }
    }

    func disappear() {
        if hasControl { act("continue") }
        share.abandon()
        setSound(false)
        stream.stop()
    }

    func setSound(_ isOn: Bool) {
        hasSound = isOn
        speaker?.stop()
        // A background run plays nothing.
        speaker = isOn && !app.options.isBackground ? Speaker(rate: 48_000) : nil
        stream.sound = { [speaker] in speaker?.play($0) }
    }

    /// Control for a request for help is private: the runtime stops the agent and hides the screen from it until control is back.
    func takeControl() {
        guard let client = stream.client, !isTaken else { return }
        if let enlarge { return enlarge(ComputerTakeover(computer: summary, help: help?.id)) }
        let request = help?.id
        run { [self] in
            var body: [String: JSONValue] = ["clientId": .string(client)]
            if let request { body["helpId"] = .string(request) }
            try await app.chat.client.computer(summary.id, "control", body: .object(body))
            answering = request
        }
    }

    func returnControl() {
        guard let client = stream.client else { return }
        guard let answering, requests.contains(where: { $0.id == answering }) else { return act("continue") }
        run { [self] in
            try await app.chat.client.answerHelp(answering, action: "continue", client: client)
            self.answering = nil
        }
    }

    func act(_ action: String) {
        guard let client = stream.client else { return }
        run { [self] in try await app.chat.client.computer(summary.id, action, body: ["clientId": .string(client)]) }
    }

    private func run(_ work: @escaping () async throws -> Void) {
        guard !isBusy else { return }
        isBusy = true
        problem = nil
        Task {
            do { try await work() } catch { problem = error.localizedDescription }
            isBusy = false
        }
    }

    var status: String {
        if isRemote, !summary.isConnected { return "Not connected" }
        if !stream.hasPicture { return state?.screen == false ? "Screen not shared" : "Preparing the computer" }
        if hasControl { return state?.secure == true ? "You have control. Prism is stopped until you press Esc." : "You have control. Esc returns it." }
        if state?.controller == "local" { return "The person at \(summary.name) has control" }
        if isTaken { return "Another viewer has control" }
        if state?.paused == true { return "Paused until you return control" }
        if state?.owner != nil { return "The agent is working" }
        return help != nil ? "Waiting for you" : isPanel ? "Ready" : "Ready. Click the screen to take control."
    }

    var needsPerson: Bool { state?.paused == true && !hasControl || help != nil && state?.owner == nil }
}
