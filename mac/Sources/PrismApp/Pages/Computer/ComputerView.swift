import PrismComputer
import PrismRuntime
import PrismUI
import SwiftUI

/// A computer's live screen, who has control of it, and what the agent asks for.
struct ComputerView: View {
    @State private var model: ComputerModel
    @State private var wantsControl = false
    private var returned: () -> Void = {}
    @Environment(\.theme) private var theme

    init(app: AppModel, summary: ComputerSummary) {
        _model = State(initialValue: ComputerModel(app: app, summary: summary, isPanel: false))
    }

    /// Beside a conversation, where taking control opens the computer in the whole window.
    init(app: AppModel, summary: ComputerSummary, enlarge: @escaping (ComputerTakeover) -> Void) {
        let model = ComputerModel(app: app, summary: summary, isPanel: true)
        model.enlarge = enlarge
        _model = State(initialValue: model)
    }

    /// Takes control as soon as the screen shows, and tells when control is back.
    init(app: AppModel, takeover: ComputerTakeover, returned: @escaping () -> Void) {
        let model = ComputerModel(app: app, summary: takeover.computer, isPanel: false)
        model.chosenHelp = takeover.help
        _model = State(initialValue: model)
        _wantsControl = State(initialValue: true)
        self.returned = returned
    }

    var body: some View {
        let (stream, summary) = (model.stream, model.summary)
        VStack(alignment: .leading, spacing: 12) {
            ZStack {
                ScreenView(stream: stream, hasControl: model.hasControl && !model.isBusy) { model.takeControl() } release: { model.returnControl() }
                    .opacity(stream.hasPicture ? 1 : 0)
                if !stream.hasPicture { waiting(summary) }
            }
            .aspectRatio(stream.size == .zero ? 16.0 / 9 : stream.size.width / stream.size.height, contentMode: .fit)
            .background(.black)
            .clipShape(.rect(cornerRadius: 12))
            .overlay { RoundedRectangle(cornerRadius: 12).stroke(model.hasControl ? theme.accent.color : theme.border.color, lineWidth: model.hasControl ? 2 : 1) }
            .frame(maxWidth: .infinity)
            ComputerControls(model: model)
            if let text = model.error { Text(text).foregroundStyle(theme.warn.color).control("computer-problem", text) }
            if let help = model.help { HelpCard(app: model.app, help: help, client: model.stream.client).id(help.id).disabled(model.isTaken) }
            if model.requests.count > 1 { others }
        }
        .onAppear { model.appear() }
        .onDisappear { model.disappear() }
        .onChange(of: model.canTakeControl, initial: true) {
            guard wantsControl, model.canTakeControl else { return }
            wantsControl = false
            model.takeControl()
        }
        // A dropped connection also ends control, and the person stays here to take it again.
        .onChange(of: model.hasControl) { if !model.hasControl, model.stream.client != nil { returned() } }
        // What the person shows is for the call, and ends with it.
        .onChange(of: model.app.voice.call.status) { if model.app.voice.call.status == .idle { model.share.stop() } }
        .onChange(of: stream.client) { if stream.client == nil { model.share.abandon("The connection to the screen dropped, so the recording was not sent.") } }
    }

    private func waiting(_ summary: ComputerSummary) -> some View {
        let isGone = model.isRemote && !summary.isConnected
        return VStack(spacing: 10) {
            if isGone { Image(systemName: "display").font(.largeTitle) } else { ProgressView().controlSize(.regular).tint(.white) }
            Text(isGone ? "Not connected" : model.state?.screen == false ? "Screen not shared" : "Preparing the computer")
            if isGone { Text("Start the computer client on \(summary.name).").font(.callout).opacity(0.7) }
            ForEach(summary.problems, id: \.message) { Text($0.message).font(.callout).opacity(0.7) }
        }
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
    }

    private var others: some View {
        PageCard(title: "Other requests") {
            ForEach(model.requests.filter { $0.id != model.help?.id }) { request in
                PressButton("help-choice:" + request.id, request.reason) { model.chosenHelp = request.id } content: {
                    PageRow { Text(request.reason).lineLimit(2).foregroundStyle(theme.body.color) }.contentShape(.rect)
                }
                .buttonStyle(.plain)
                .disabled(model.hasControl || model.isBusy)
            }
        }
    }
}
