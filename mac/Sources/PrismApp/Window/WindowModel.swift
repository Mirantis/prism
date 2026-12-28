import Foundation
import Observation
import PrismChat
import PrismRuntime
import PrismTranscript

/// What one window shows.
@MainActor
@Observable
final class WindowModel {
    enum Page: Hashable, Codable { case chat, tasks, activity, computer, extensionPage(id: String, page: String) }
    enum Panel: Identifiable {
        case palette, feedback, context(ContextBreakdown), changes(WorkspaceChanges), signIn(String), task(ScheduledTask?), webhook(WebhookSubscription?), workflow(ScheduledTask), spending(String)
        var id: String {
            switch self {
            case .palette: "palette"
            case .feedback: "feedback"
            case .context: "context"
            case .changes: "changes"
            case .signIn: "sign-in"
            case .task: "task"
            case .webhook: "webhook"
            case .workflow: "workflow"
            case .spending: "spending"
            }
        }
        /// Whether the person writes in it, so the app does not quit while it is open.
        var holdsText: Bool {
            switch self {
            case .feedback, .task, .webhook: true
            case .palette, .context, .changes, .signIn, .workflow, .spending: false
            }
        }
    }

    let app: AppModel
    var page = Page.chat { didSet { if page != .computer { takeover = nil } } }
    /// The computer that the person took control of beside the conversation. It fills the window until control is back.
    private(set) var takeover: ComputerTakeover?
    /// The conversation on the screen. `nil` until the app knows the latest one, and in Quick Ask until the first message.
    private(set) var thread: String? { didSet { shown = conversation } }
    /// Keeps the conversation in memory while the window shows it.
    @ObservationIgnored private var shown: Conversation?
    var panel: Panel?
    /// Counts the saved forms, so a page reads its list again.
    private(set) var edits = 0
    var isFinding = false
    var findText = ""
    /// The computer shown beside the conversation.
    private(set) var computer: String?
    let composer: ComposerModel
    /// Asks the chat view to scroll to a message.
    var target: String?

    /// The small panel over other apps.
    let isQuickAsk: Bool

    init(app: AppModel, thread: String?, isQuickAsk: Bool = false) {
        self.isQuickAsk = isQuickAsk
        self.app = app
        self.thread = thread
        isFresh = thread == nil && !isQuickAsk
        composer = ComposerModel(app: app, newDraft: isQuickAsk ? "quick-ask" : "new")
        composer.load(thread)
        if let thread, !isQuickAsk { show(thread) } else { shown = conversation }
    }

    /// The folder that the conversation works in.
    var folder: String? { app.chat.threads.first { $0.id == thread }?.workspaceRoot }
    var conversation: Conversation? { thread.map { app.chat.conversation($0) } }

    var title: String {
        guard let thread else { return "Prism" }
        return app.chat.threads.first { $0.id == thread }?.displayName ?? "Conversation"
    }

    /// False once the window shows something that the person, a link or an earlier run chose.
    private(set) var isFresh: Bool

    func open(thread id: String?) {
        isFresh = false
        page = .chat
        guard id != thread else { return }
        leave()
        composer.load(id)
        show(id)
    }

    /// Lets go of the conversation on the screen.
    private func leave() {
        making = nil
        isFinding = false
        findText = ""
        leaveVoice()
    }

    /// The app uses another runtime now, which has other conversations. Each draft stays with the runtime that it was written for.
    func runtimeChanged() {
        leave()
        panel = nil
        computer = nil
        target = nil
        page = .chat
        thread = nil
        composer.load(nil)
        isFresh = !isQuickAsk
    }

    private func show(_ id: String?) {
        thread = id
        guard let id else { return }
        Task {
            await app.chat.open(id)
            // Another client can have removed it. The latest one takes its place.
            guard thread == id, conversation?.isMissing == true, !isQuickAsk else { return }
            await app.chat.loadThreads()
            if let latest = try? await app.chat.latestThread(), latest != id { open(thread: latest) }
        }
        if !isQuickAsk { Task { await app.store.set(id, "last-thread", in: .state) } }
    }

    /// Makes a conversation. The window is empty and ready at once, and what the person types goes with it.
    func newConversation(folder: String? = nil, text: String = "") {
        let folder = folder ?? app.settings[Settings.defaultFolder].nonEmpty.flatMap { app.isRuntimeLocal ? $0 : nil }
        let isSingle = !app.canStartConversation
        let before = thread
        open(thread: nil)
        if !text.isEmpty { composer.restore(text: text, files: [], error: nil) }
        let chat = app.chat
        let making = Task { isSingle ? try await chat.latestThread() : try await chat.createThread(folder: folder).id }
        self.making = making
        Task {
            do {
                let id = try await making.value
                if self.making == making { adopt(id) }
            } catch {
                guard self.making == nil || self.making == making, thread == nil, app.chat === chat else { return }
                self.making = nil
                if let before { open(thread: before) }
                composer.error = error.localizedDescription
            }
        }
    }

    /// The conversation that the runtime makes for this window now.
    @ObservationIgnored private var making: Task<String, any Error>?

    /// Shows a conversation in a window that has none. Words that the person already typed stay.
    private func adopt(_ id: String) {
        guard thread == nil else { return }
        making = nil
        composer.move(to: id)
        show(id)
    }

    /// Shows the latest conversation in a window that has none yet. Words that the person already typed stay.
    func showLatest() async {
        guard isFresh, let latest = try? await app.chat.latestThread(), isFresh else { return }
        isFresh = false
        adopt(latest)
    }

    /// Moves to the conversation above or below in the sidebar.
    func step(_ step: Int) {
        let threads = ThreadGroup.groups(of: app.chat.threads).flatMap(\.threads)
        guard !threads.isEmpty else { return }
        let index = threads.firstIndex { $0.id == thread }.map { $0 + step } ?? 0
        if threads.indices.contains(index) { open(thread: threads[index].id) }
    }

    func showComputer(_ id: String?) {
        computer = id
        if id != nil { page = .chat }
    }

    func takeControl(_ takeover: ComputerTakeover) {
        self.takeover = takeover
        page = .computer
    }

    /// Shows the computer that the agent uses in this conversation, or the first one that is connected.
    func toggleComputer() {
        guard computer == nil else { return showComputer(nil) }
        Task {
            let all = (try? await app.chat.client.computers()) ?? []
            let used = all.first { $0.owner?.threadId == thread && thread != nil }
            showComputer((used ?? all.first(where: \.isConnected) ?? all.first)?.id ?? ComputerSummary.localID)
        }
    }

    func closeEditor(saved: Bool) {
        panel = nil
        if saved { edits += 1 }
    }

    func startFinding() { isFinding = true }

    // MARK: Sending

    /// Sends what the composer holds: a command, or a message.
    func send() {
        let text = composer.text.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = composer.files
        guard composer.canSend else { return }
        composer.clear()
        if text.hasPrefix("/"), files.isEmpty { return runCommand(text, isTyped: true) }
        deliver(text, files.compactMap(\.attachment))
    }

    /// Runs a command. A line that names none is sent as a message. A line that the person typed comes back when it can't run.
    func runCommand(_ line: String, isTyped: Bool = false) {
        let chat = app.chat
        Task {
            do {
                let id = try await currentThread()
                let isCommand = await chat.run(line, in: id) { panel in
                    switch panel {
                    case .context(let breakdown): self.panel = .context(breakdown)
                    case .changes(let changes): self.panel = .changes(changes)
                    case .feedback: self.panel = .feedback
                    }
                }
                if !isCommand { chat.send(line, in: id) }
            } catch {
                if isTyped { composer.restore(text: line, files: [], error: error.localizedDescription) } else { composer.error = error.localizedDescription }
            }
        }
    }

    func deliver(_ text: String, _ attachments: [Attachment]) {
        let chat = app.chat
        if let thread {
            chat.send(text, attachments: attachments, in: thread)
            return
        }
        Task {
            do {
                chat.send(text, attachments: attachments, in: try await currentThread())
            } catch {
                composer.restore(text: text, files: attachments, error: error.localizedDescription)
            }
        }
    }

    /// Starts a voice chat. A call keeps its words in a conversation, so a new conversation is made before the call starts.
    func startCall() {
        guard starting == nil else { return }
        starting = Task {
            do {
                let id = try await currentThread()
                if !Task.isCancelled, app.voice.call.status == .idle { app.voice.toggleCall(thread: id) }
            } catch { composer.error = error.localizedDescription }
            if !Task.isCancelled { starting = nil }
        }
    }

    /// The call that waits for its conversation.
    @ObservationIgnored private var starting: Task<Void, Never>?
    var isStartingCall: Bool { starting != nil }

    /// Ends what uses the microphone here, because the window closes or shows something else.
    func leaveVoice() {
        starting?.cancel()
        starting = nil
        app.voice.leave(composer)
        if isQuickAsk { app.voice.endCall(in: thread) }
    }

    func stopReply() {
        guard let thread else { return }
        Task { [chat = app.chat] in await chat.cancel(thread) }
    }

    /// The conversation on the screen, or the one that is made for this window. The person can open another one during the
    /// request, and what they sent still belongs to the first.
    private func currentThread() async throws -> String {
        if let thread { return thread }
        let isNew = isQuickAsk && app.canStartConversation
        let making = making ?? Task { [chat = app.chat] in isNew ? try await chat.createThread().id : try await chat.latestThread() }
        self.making = making
        do {
            let id = try await making.value
            if self.making == making {
                isFresh = false
                adopt(id)
            }
            return id
        } catch {
            if self.making == making { self.making = nil }
            throw error
        }
    }

    /// Puts a message that was not sent back into the composer.
    func edit(_ id: String) {
        guard let message = app.chat.withdraw(id) else { return }
        composer.restore(text: message.content, files: message.attachments ?? [], error: nil)
    }
}
