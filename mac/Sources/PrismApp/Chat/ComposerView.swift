import PrismChat
import PrismUI
import SwiftUI
import UniformTypeIdentifiers

/// Where a person writes: the text, the files, the commands that `/` lists, and the buttons.
struct ComposerView: View {
    let app: AppModel
    let window: WindowModel
    @Bindable var model: ComposerModel
    let state: ChatViewState
    let resized: (CGFloat) -> Void
    let toEnd: () -> Void
    @State private var textHeight: CGFloat = 20
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 8) {
            Spacer(minLength: 0)
            if !state.isAtEnd, window.thread != nil, model.commands.isEmpty { endButton }
            if !model.commands.isEmpty { CommandList(model: model) }
            VStack(spacing: 6) {
                box
                if let error = model.error ?? app.voice.dictation.error ?? app.voice.call.error { Text(error).font(.callout).foregroundStyle(theme.err.color).control("composer-error", error) }
            }
            .padding(.bottom, 16)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { resized($0) }
        }
        .frame(maxWidth: min(app.settings[Settings.conversationWidth].points, 900) + 32)
        .padding(.horizontal, 16)
        .frame(maxWidth: .infinity)
    }

    private var endButton: some View {
        PressButton("scroll-to-end", "Go to latest message", action: toEnd) {
            Image(systemName: "arrow.down").font(.system(size: 13, weight: .semibold)).frame(width: 32, height: 32).contentShape(.circle)
        }
        .buttonStyle(.plain)
        .surface(cornerRadius: 16, app: app)
        .help("Go to latest message (⌘↓)")
    }

    private var box: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !model.files.isEmpty { FileChips(model: model) }
            if [.recording, .transcribing].contains(app.voice.dictation.status) { DictationBar(dictation: app.voice.dictation) }
            ComposerTextView(model: model, theme: theme, size: app.settings[Settings.messageSize], sendKey: app.settings[Settings.sendWith], placeholder: placeholder,
                             height: $textHeight) { window.send() }
                .frame(height: min(max(textHeight, 20), 240))
                .padding(.horizontal, 4)
            HStack(spacing: 4) {
                PressButton("attach", "Attach files") { AppCommand.run("attach", app) } content: { icon("plus") }.help("Attach files (⇧⌘A)")
                Spacer(minLength: 8)
                if app.voice.dictation.status == .idle, app.voice.call.status == .idle {
                    PressButton("dictate", "Dictate") { AppCommand.run("dictate", app) } content: { icon("mic") }.help("Dictate (⇧⌘D)").disabled(!model.isConnected)
                    PressButton("voice-chat", "Voice chat") { AppCommand.run("voice-chat", app) } content: { icon("waveform") }.help("Talk with the agent (⌥⌘V)").disabled(!model.isConnected)
                }
                if isWorking {
                    PressButton("stop", "Stop response") { AppCommand.run("stop", app) } content: { icon("stop.fill") }.help("Stop response (⌘.)")
                }
                sendButton
            }
            .buttonStyle(.plain)
        }
        .padding(EdgeInsets(top: 12, leading: 12, bottom: 8, trailing: 8))
        .surface(cornerRadius: 22, app: app)
        .dropDestination(for: URL.self) { urls, _ in
            let files = urls.filter(\.isFileURL)
            model.add(files)
            return !files.isEmpty
        }
    }

    private func icon(_ name: String) -> some View {
        Image(systemName: name).font(.system(size: 14, weight: .medium)).foregroundStyle(theme.secondary.color).frame(width: 30, height: 30).contentShape(.circle)
    }

    private var sendButton: some View {
        PressButton("send", "Send") { window.send() } content: {
            Image(systemName: "arrow.up").font(.system(size: 14, weight: .bold))
                .foregroundStyle(model.canSend ? theme.onFill.color : theme.faint.color)
                .frame(width: 30, height: 30)
                .background(model.canSend ? theme.fill.color : theme.selected.color, in: .circle)
                .contentShape(.circle)
        }
        .disabled(!model.canSend)
        .help(isWorking ? "Send. The running response picks this up." : "Send")
    }

    private var isWorking: Bool { window.conversation.map { $0.turn != .idle } ?? false }
    private var placeholder: String { "Message \(app.chat.agent?.name ?? "Prism")" }
}
