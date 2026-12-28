import PrismComputer
import PrismRuntime
import PrismUI
import SwiftUI

/// Under the screen: who has control and what the person can do. The runtime's own computer also has sound and voice.
struct ComputerControls: View {
    let model: ComputerModel
    @Environment(\.theme) private var theme

    private var call: CallState { CallState(isLive: model.app.voice.call.status == .live, isIdle: model.app.voice.call.status == .idle) }
    private struct CallState { let isLive: Bool; let isIdle: Bool }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            // Beside a conversation there is no room for the words and the buttons in one line.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    status.lineLimit(1).fixedSize()
                    Spacer()
                    buttons
                }
                VStack(alignment: .leading, spacing: 10) {
                    status.fixedSize(horizontal: false, vertical: true)
                    buttons
                }
            }
            if !model.isRemote { sound }
            if !model.isPanel, !call.isIdle { CallBar(app: model.app, call: model.app.voice.call, isElsewhere: false) }
        }
        .disabled(model.isBusy)
    }

    private var status: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Circle().fill(model.needsPerson ? theme.warn.color : model.stream.hasPicture ? theme.ok.color : theme.faint.color).frame(width: 8, height: 8)
            Text(model.status).foregroundStyle(theme.secondary.color).control("computer-status", "Status", value: model.status)
            if let count = model.state?.waiting?.count, count > 0 { Text("\(count) waiting").font(.callout).foregroundStyle(theme.secondary.color).control("computer-waiting", "Waiting", value: String(count)) }
        }
    }

    private var buttons: some View {
        HStack(spacing: 10) {
            if let thread = model.thread, !model.isPanel { PressButton("computer-thread", "Open Conversation") { model.app.show(thread: thread) } }
            if model.state?.owner != nil { PressButton("computer-stop", "Stop Task") { model.act("stop") } }
            if model.hasControl || (model.state?.paused == true && !model.isTaken) {
                PressButton("computer-continue", "Return Control") { model.returnControl() }.buttonStyle(.borderedProminent)
            } else {
                PressButton("computer-control", "Take Control") { model.takeControl() }.disabled(model.isTaken || model.stream.client == nil || !model.stream.hasPicture)
            }
        }
        .fixedSize()
    }

    private var sound: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) { soundButtons }
            VStack(alignment: .leading, spacing: 10) { soundButtons }
        }
    }

    @ViewBuilder private var soundButtons: some View {
        PressButton("computer-sound", model.hasSound ? "Mute Sound" : "Play Sound", value: model.hasSound ? "on" : "off") { model.setSound(!model.hasSound) } content: {
            Label(model.hasSound ? "Mute Sound" : "Play Sound", systemImage: model.hasSound ? "speaker.wave.2" : "speaker.slash")
        }
        if !model.isPanel { Spacer() }
        if !model.isPanel, call.isIdle {
            PressButton("computer-talk", "Talk") { model.app.voice.toggleCall(thread: nil, computer: true) } content: { Label("Talk", systemImage: "mic") }
                .disabled(model.app.voice.isBusy)
        }
        if !call.isIdle { showing }
    }

    /// The person's own screen, during a call.
    private var showing: some View {
        let share = model.share
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) { showingButtons(share) }.fixedSize()
            VStack(alignment: .leading, spacing: 10) { showingButtons(share) }
        }
        .disabled(model.app.options.isBackground)
    }

    @ViewBuilder private func showingButtons(_ share: ScreenShare) -> some View {
        PressButton("share-screen", share.isSharing ? "Stop Sharing" : "Share My Screen…") { share.isSharing ? share.stop() : share.choose { [model] in model.stream.send($0) } }
            .disabled(share.recordingStart != nil || !call.isLive)
        if let start = share.recordingStart {
            Text(start, style: .timer).monospacedDigit().foregroundStyle(theme.err.color)
            PressButton("record-screen", "Stop Recording") { share.stop() }
        } else if model.app.voice.call.isAboutComputer {
            PressButton("record-screen", "Record My Screen…") { share.choose(records: true) { [model] in model.stream.send($0) } }
                .help("Records your screen and your voice, for up to five minutes, and gives both to the agent.")
                .disabled(!call.isLive || model.stream.client == nil)
        }
    }
}
