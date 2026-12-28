import PrismRuntime
import PrismUI
import SwiftUI

/// Under the toolbar: the state of the connection when there is something to say, and the find bar.
struct ChatTopBar: View {
    let app: AppModel
    @Bindable var window: WindowModel
    let state: ChatViewState
    let find: (Int) -> Void
    let resized: (CGFloat) -> Void
    @FocusState private var isFocused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 8) {
            if window.isQuickAsk { QuickAskBar(app: app, window: window) }
            if window.isFinding { findBar }
            if let notice { NoticeBar(notice: notice) }
            if let thread = window.thread, !window.isQuickAsk { ComputerWait(app: app, thread: thread) }
            if let computer { ComputerBar(app: app, window: window, computer: computer).id(computer.id) }
            if isInCall { CallBar(app: app, call: app.voice.call, isElsewhere: app.voice.call.thread != window.thread).frame(maxWidth: min(app.settings[Settings.conversationWidth].points, 720)) }
        }
        .padding(.top, window.isQuickAsk || window.isFinding || notice != nil || computer != nil || isInCall ? 8 : 0)
        .padding(.horizontal, 16)
        .frame(maxWidth: .infinity)
        .task(id: app.chat.status) { if app.chat.status == .connected, !window.isQuickAsk { await app.readUsageNotice() } }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { resized($0) }
        .frame(maxHeight: .infinity, alignment: .top)
    }

    /// The computer that the agent uses for this conversation, while it is not beside the conversation.
    private var computer: ComputerSummary? {
        guard !window.isQuickAsk, let thread = window.thread else { return nil }
        return app.chat.computer?.computers?.first { $0.owner?.threadId == thread && $0.id != window.computer }
    }

    /// The call shows in every conversation, so the person can always end it.
    private var isInCall: Bool { app.voice.call.status != .idle && (!window.isQuickAsk || app.voice.call.thread != nil && app.voice.call.thread == window.thread) }

    private var findBar: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").foregroundStyle(theme.secondary.color)
            TextField("Find in conversation", text: $window.findText)
                .textFieldStyle(.plain)
                .focused($isFocused)
                .onSubmit { find(-1) }
                .onExitCommand(perform: close)
                .onKeyPress(characters: ["j", "k", "\n", "\u{b}"]) { press in
                    guard app.settings[Settings.controlJK], press.modifiers == .control else { return .ignored }
                    find(["j", "\n"].contains(press.characters) ? 1 : -1)
                    return .handled
                }
                .control("find-field", "Find", value: window.findText, fill: { window.findText = $0 })
            if !window.findText.isEmpty {
                Text(state.matches.count == 0 ? "Not found" : "\(state.matches.current) of \(state.matches.count)")
                    .font(.callout).monospacedDigit().foregroundStyle(theme.secondary.color)
                    .control("find-count", "Matches", value: "\(state.matches.current)/\(state.matches.count)")
            }
            PressButton("find-previous", "Previous match", symbol: "chevron.up") { find(-1) }.disabled(state.matches.count == 0)
            PressButton("find-next", "Next match", symbol: "chevron.down") { find(1) }.disabled(state.matches.count == 0)
            PressButton("find-close", "Close", symbol: "xmark", action: close)
        }
        .buttonStyle(.borderless)
        .padding(.horizontal, 12)
        .frame(height: 36)
        .frame(maxWidth: 460)
        .surface(cornerRadius: 18, app: app)
        .frame(maxWidth: .infinity, alignment: .trailing)
        .onAppear { isFocused = true }
    }

    private func close() {
        window.isFinding = false
        window.composer.focus()
    }

    private var notice: NoticeBar.Notice? {
        let chat = app.chat
        if chat.status == .unsupported {
            return .init(id: "unsupported", text: "This Prism agent and the app are too far apart in version. Update Prism.", isError: true,
                         action: ("Update", { app.updates.update() }))
        }
        if app.needsRuntime { return nil }
        if let problem = app.addressProblem {
            return .init(id: "address", text: problem, isError: true, action: ("Settings…", { SettingsWindowController.show(app, pane: .runtime) }))
        }
        if let error = chat.connectError, chat.status != .connected {
            return .init(id: "disconnected", text: "Can’t reach Prism at \(app.address.absoluteString). \(error)", isError: true,
                         action: ("Try Again", { Task { await chat.reconnect() } }))
        }
        if let error = window.conversation?.loadError {
            return .init(id: "load-error", text: error, isError: true, action: ("Try Again", { if let id = window.thread { Task { await chat.open(id) } } }))
        }
        if window.conversation?.isCompacting == true { return .init(id: "compacting", text: "Compacting conversation…") }
        if app.showsUsageNotice, !window.isQuickAsk {
            return .init(id: "usage-data", text: "Prism sends usage data to Mirantis.", symbol: "chart.bar",
                         link: ("What is sent", URL(string: "https://github.com/Mirantis/prism/blob/main/docs/configuration.md#observability")!),
                         action: ("Got It", { app.dismissUsageNotice() }))
        }
        return nil
    }
}
