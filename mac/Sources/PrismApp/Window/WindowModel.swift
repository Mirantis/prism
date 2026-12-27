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
    private(set) var thread: String?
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
        isFinding = false
        findText = ""
        composer.load(id)
        show(id)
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
        // An agent that keeps one conversation has no new ones.
        let isSingle = app.chat.agent?.threadMode == .single
        let before = thread
        open(thread: nil)
        if !text.isEmpty { composer.restore(text: text, files: [], error: nil) }
        let making = Task { [chat = app.chat] in isSingle ? try await chat.latestThread() : try await chat.createThread(folder: folder).id }
        self.making = making
        Task {
            do { adopt(try await making.value) } catch {
                guard thread == nil else { return }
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
        if text.hasPrefix("/"), files.isEmpty { return runCommand(text) }
        composer.clear()
        deliver(text, files.compactMap(\.attachment))
    }

    /// Runs a command. A line that names none is sent as a message.
    func runCommand(_ line: String) {
        composer.clear()
        Task {
            do {
                let id = try await currentThread()
                let isCommand = await app.chat.run(line, in: id) { panel in
                    switch panel {
                    case .context(let breakdown): self.panel = .context(breakdown)
                    case .changes(let changes): self.panel = .changes(changes)
                    case .feedback: self.panel = .feedback
                    }
                }
                if !isCommand { app.chat.send(line, in: id) }
            } catch {
                composer.restore(text: line, files: [], error: error.localizedDescription)
            }
        }
    }

    func deliver(_ text: String, _ attachments: [Attachment]) {
        if let thread {
            app.chat.send(text, attachments: attachments, in: thread)
            return
        }
        Task {
            do {
                app.chat.send(text, attachments: attachments, in: try await currentThread())
            } catch {
                composer.restore(text: text, files: attachments, error: error.localizedDescription)
            }
        }
    }

    /// Starts a voice chat. A call keeps its words in a conversation, so a new conversation is made before the call starts.
    func startCall() {
        Task {
            do { app.voice.toggleCall(thread: try await currentThread()) } catch { composer.error = error.localizedDescription }
        }
    }

    private func currentThread() async throws -> String {
        if let thread { return thread }
        let id = if let making { try await making.value } else { isQuickAsk ? try await app.chat.createThread().id : try await app.chat.latestThread() }
        isFresh = false
        adopt(id)
        // The window can have got its conversation during the request. The message belongs to the one on the screen.
        return thread ?? id
    }

    /// Puts a message that was not sent back into the composer.
    func edit(_ id: String) {
        guard let message = app.chat.withdraw(id) else { return }
        composer.restore(text: message.content, files: message.attachments ?? [], error: nil)
    }
}
