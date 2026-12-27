import Foundation
import Observation
import PrismRuntime
import PrismText

/// The state of the connection to one runtime, shared by every window.
@MainActor
@Observable
public final class ChatModel {
    public private(set) var status = ConnectionStatus.connecting
    public private(set) var agent: AgentSummary?
    public private(set) var viewer: Viewer?
    public private(set) var threads: [ConversationThread] = []
    /// The last read of the conversations failed, so `threads` can be old or empty.
    public private(set) var isThreadListStale = false
    public private(set) var computer: ComputerStatus?
    public private(set) var update: UpdateEvent?
    public private(set) var turns: [String: TurnState] = [:]
    public private(set) var outbox = Outbox()
    public private(set) var connectError: String?
    public private(set) var isAgentLoaded = false
    public private(set) var pageChanges: [PageEvent: Int] = [:]
    /// Waiting questions and help requests by conversation, for the badge.
    public private(set) var waiting: [String: Set<String>] = [:]
    public private(set) var extensionCommands: [ExtensionCommand] = []
    public private(set) var extensions: [Extension] = []
    public private(set) var canSendFeedback = false

    public let client: RuntimeClient
    public let store: LocalStore
    @ObservationIgnored let socket: ChatSocket
    @ObservationIgnored private var conversations: [String: Conversation] = [:]
    @ObservationIgnored private var recent: [String] = []
    @ObservationIgnored private var listening: Task<Void, Never>?
    /// The conversations being loaded again after a gap. Their events wait, so an old page can't undo a new event.
    @ObservationIgnored private var held: [String: [Message]] = [:]
    @ObservationIgnored private var hasRuntimeState = false

    /// Things other parts of the app react to, such as a notification for a reply.
    public enum Moment: Sendable {
        case reply(Message)
        case question(Message)
        case failed(thread: String, String)
        case voice(VoiceEvent)
        case dictation(DictationEvent)
        case audio(Data)
        case refused(PendingMessage)
        case computerChanged
    }
    @ObservationIgnored public var onMoment: (Moment) -> Void = { _ in }

    public init(client: RuntimeClient, store: LocalStore, version: String, socket: ChatSocket? = nil) {
        self.client = client
        self.store = store
        self.socket = socket ?? ChatSocket(url: client.webSocketURL("/api/ws"), version: version)
    }

    // MARK: Start

    public func start() async {
        outbox = Outbox(await store.all(PendingMessage.self, in: .outbox).values.sorted { $0.message.createdAt < $1.message.createdAt })
        if agent == nil { agent = await store.get(AgentSummary.self, "agent", in: .state) }
        if threads.isEmpty { threads = await store.get([ConversationThread].self, "threads", in: .threads) ?? [] }
        listening = Task { [weak self, events = socket.events] in
            for await event in events { await self?.handle(event) }
        }
        await socket.start()
        await loadAgent()
    }

    public func stop() async {
        listening?.cancel()
        await socket.stop()
    }

    public func reconnect() async {
        await socket.reconnectNow()
        await loadAgent()
    }
    public func wake() async { await socket.probe() }

    public func loadAgent() async {
        do {
            let agent = try await client.me()
            self.agent = agent
            isAgentLoaded = true
            connectError = nil
            await store.set(agent, "agent", in: .state)
            async let threads: () = loadThreads()
            async let commands: () = loadCommands()
            async let update: () = loadUpdate()
            _ = await (threads, commands, update)
        } catch {
            connectError = error.localizedDescription
        }
    }

    /// The runtime tells an update once, so one that it found earlier is read here.
    private func loadUpdate() async {
        guard let status = try? await client.updateStatus() else { return }
        let version = status.latestVersion ?? status.currentVersion
        update = !status.enabled ? nil : status.applying ? UpdateEvent(status: .updating, version: version) : status.updateAvailable ? UpdateEvent(status: .available, version: version) : nil
    }

    public func loadThreads() async {
        let known = Set(threads.map(\.id))
        guard let agent else { return }
        guard var list = try? await client.threads(of: agent) else { return isThreadListStale = true }
        isThreadListStale = false
        // A conversation that started during the request can be missing from the answer.
        list.insert(contentsOf: threads.filter { thread in !known.contains(thread.id) && !list.contains { $0.id == thread.id } }, at: 0)
        threads = list
        await store.set(list, "threads", in: .threads)
    }

    /// What extensions add, and what this runtime offers.
    public func loadCommands() async {
        if let list = try? await client.extensions() { extensions = list }
        if let commands = try? await client.extensionCommands() { extensionCommands = commands }
        if let available = try? await client.feedbackAvailable() { canSendFeedback = available }
    }

    // MARK: Conversations

    public func conversation(_ id: String) -> Conversation {
        recent.removeAll { $0 == id }
        recent.append(id)
        if let conversation = conversations[id] { return conversation }
        let conversation = Conversation(id: id)
        conversation.turn = turns[id] ?? .idle
        conversations[id] = conversation
        // A few recent conversations stay ready. The others are loaded again when they open.
        if recent.count > 12 { conversations[recent.removeFirst()] = nil }
        return conversation
    }

    /// Shows the copy on disk at once, then the runtime's newest page.
    public func open(_ id: String) async {
        let conversation = conversation(id)
        if !conversation.isLoaded, conversation.messages.isEmpty, let copy = await store.get([Message].self, id, in: .conversation), !conversation.isLoaded {
            conversation.load(copy, hasOlder: true)
            conversation.isLoaded = false
        }
        await reload(conversation)
    }

    func reload(_ conversation: Conversation) async {
        guard let agent else { return }
        if held[conversation.id] == nil { held[conversation.id] = [] }
        do {
            let page = try await client.thread(conversation.id, of: agent, limit: Conversation.pageSize)
            conversation.load(page.messages ?? [], hasOlder: (page.messages?.count ?? 0) >= Conversation.pageSize)
            for message in held.removeValue(forKey: conversation.id) ?? [] { conversation.upsert(message) }
            findWaiting(in: conversation)
            await keepCopy(of: conversation)
        } catch {
            for message in held.removeValue(forKey: conversation.id) ?? [] { conversation.upsert(message) }
            conversation.isMissing = (error as? RuntimeError)?.isMissing == true
            conversation.loadError = conversation.isMissing ? "This conversation no longer exists." : error.localizedDescription
        }
    }

    public func loadOlder(_ conversation: Conversation) async {
        guard let agent, conversation.hasOlder, conversation.isLoaded, !conversation.isLoadingOlder, conversation.messages.count < Conversation.longest,
            let first = conversation.messages.first
        else { return }
        conversation.isLoadingOlder = true
        defer { conversation.isLoadingOlder = false }
        guard let page = try? await client.thread(conversation.id, of: agent, limit: Conversation.pageSize, before: first.id).messages else { return }
        conversation.prepend(page, hasOlder: page.count >= Conversation.pageSize)
    }

    /// Loads older messages until the wanted one is there.
    public func load(_ conversation: Conversation, until message: String) async {
        while !conversation.messages.contains(where: { $0.id == message }), conversation.hasOlder {
            let count = conversation.messages.count
            await loadOlder(conversation)
            if conversation.messages.count == count { return }
        }
    }

    /// The newest conversation, or a new one when there is none.
    public func latestThread() async throws -> String {
        if let latest = threads.first { return latest.id }
        // Two windows that ask at once get the same one.
        let request = findingLatest ?? Task { try await make { try await $0.latestThread(of: $1) }.id }
        findingLatest = request
        defer { findingLatest = nil }
        return try await request.value
    }

    @ObservationIgnored private var findingLatest: Task<String, any Error>?

    public func createThread(folder: String? = nil) async throws -> ConversationThread {
        let newest = threads.first
        return try await make { client, agent in
            guard let folder else { return try await client.createThread(of: agent) }
            // The newest one in this folder is used again while nobody wrote in it, as the runtime does without a folder.
            if let newest, newest.workspaceRoot == folder, try await client.thread(newest.id, of: agent, limit: 1).messages?.isEmpty == true { return newest }
            return try await client.createThread(of: agent, folder: folder)
        }
    }

    private func make(_ request: (RuntimeClient, AgentSummary) async throws -> ConversationThread) async throws -> ConversationThread {
        if agent == nil { await loadAgent() }
        guard let agent else { throw RuntimeError(message: connectError ?? "Prism is not connected.") }
        let thread = try await request(client, agent)
        threads.removeAll { $0.id == thread.id }
        threads.insert(thread, at: 0)
        let conversation = conversation(thread.id)
        conversation.load(thread.messages ?? [], hasOlder: false)
        return thread
    }

    public func rows(of conversation: Conversation) -> [TranscriptRow] {
        conversation.rows(pending: outbox.messages(in: conversation.id), viewer: viewer)
    }

    private func keepCopy(of conversation: Conversation) async {
        await store.set(Array(conversation.messages.suffix(Conversation.pageSize)), conversation.id, in: .conversation)
        await store.trim(.conversation, to: 5)
    }

    // MARK: Sending

    @discardableResult
    public func send(_ text: String, attachments: [Attachment] = [], in thread: String) -> String {
        let message = Message(id: UUID().uuidString.lowercased(), threadId: thread, role: .user, content: text,
                              createdAt: Date(), attachments: attachments.isEmpty ? nil : attachments, senderId: viewer?.id, senderName: viewer?.name)
        outbox.add(message)
        guard text.count <= Outbox.longestText else {
            outbox.fail(message.id, "The message is too long. The limit is \(Outbox.longestText.formatted()) characters.")
            return message.id
        }
        deliver(message)
        return message.id
    }

    private func deliver(_ message: Message) {
        Task {
            await store.set(outbox.messages.first { $0.id == message.id }, message.id, in: .outbox)
            await socket.send(message)
        }
    }

    public func retry(_ id: String) { outbox.retry(id).map(deliver) }

    /// Takes a message back into the composer.
    public func withdraw(_ id: String) -> Message? {
        Task { await store.remove(id, in: .outbox) }
        return outbox.remove(id)?.message
    }

    public func cancel(_ thread: String) async {
        if await socket.cancel(thread: thread) { conversation(thread).addNote("Response stopped") }
    }

    // MARK: Cards

    public func answer(_ card: QuestionCard, _ answers: [QuestionCard.Answer], in message: String, thread: String) async throws {
        do {
            replaceBlock(card.id, with: try await client.answer(card: card.id, answers).json, type: "question_card", message: message, thread: thread)
        } catch let error as RuntimeError where error.isConflict {
            // Somebody else answered first.
            if let newer = error.body?["card"] { replaceBlock(card.id, with: newer, type: "question_card", message: message, thread: thread) } else { throw error }
        }
    }

    public func press(ui id: String, element: String, message: String, thread: String) async throws {
        do {
            replaceBlock(id, with: try await client.press(ui: id, element: element).json, type: "generated_ui", message: message, thread: thread)
        } catch let error as RuntimeError where error.isConflict {
            if let newer = error.body?["ui"] { replaceBlock(id, with: newer, type: "generated_ui", message: message, thread: thread) } else { throw error }
        }
    }

    private func replaceBlock(_ id: String, with block: JSONValue, type: String, message: String, thread: String) {
        let conversation = conversation(thread)
        guard var copy = conversation.messages.first(where: { $0.id == message }), var fields = block.object else { return }
        fields["type"] = .string(type)
        copy.blocks = copy.blocks?.map { $0["id"]?.string == id ? .object(fields) : $0 }
        conversation.upsert(copy)
        findWaiting(in: conversation)
    }

    private func findWaiting(in conversation: Conversation) {
        var ids: Set<String> = []
        for message in conversation.messages.suffix(20) {
            if let card = message.questionCard, card.status == .waiting { ids.insert(card.id) }
            for help in message.computerHelp where help.status == "waiting" { ids.insert(help.id) }
        }
        waiting[conversation.id] = ids.isEmpty ? nil : ids
    }

    // MARK: Events

    func handle(_ event: SocketEvent) async {
        switch event {
        case .status(let next):
            status = next
            if next == .disconnected, isAgentLoaded { connectError = nil }
        case .welcome(let welcome): await handle(welcome)
        case .message(let message): await handle(message)
        case .turn(let turn): handle(turn)
        case .thread(let thread): handle(thread)
        // `/context` reads the usage when a person asks for it.
        case .context: break
        case .compaction(let compaction): handle(compaction)
        case .computer(let status):
            computer = status
            onMoment(.computerChanged)
        case .update(let event): update = event
        case .page(let event): pageChanges[event, default: 0] += 1
        case .sent(let id, let ack):
            // The message's own event takes it off the list, except for one that was stored earlier.
            if ack.duplicate { await forget(id) } else { await store.remove(id, in: .outbox) }
        case .refused(let id, let nack): await handle(nack, for: id)
        case .voice(let event): onMoment(.voice(event))
        case .dictation(let event): onMoment(.dictation(event))
        case .audio(let data): onMoment(.audio(data))
        }
    }

    private func handle(_ welcome: Welcome) async {
        viewer = welcome.you
        if let computer = welcome.snapshot.computer { self.computer = computer }
        turns = Dictionary(welcome.snapshot.turns.map { ($0.threadId, $0.state) }, uniquingKeysWith: { $1 })
        for (id, conversation) in conversations {
            conversation.turn = turns[id] ?? .idle
            conversation.step = welcome.snapshot.turns.first { $0.threadId == id }?.step
        }
        waiting = Dictionary(grouping: welcome.snapshot.questionCards ?? [], by: \.threadId).mapValues { Set($0.map(\.id)) }
        for message in outbox.unsent { await socket.send(message) }
        let isFirst = !hasRuntimeState
        hasRuntimeState = true
        guard !welcome.resumed, !isFirst || !isAgentLoaded else { return }
        for conversation in conversations.values where conversation.isLoaded { held[conversation.id] = [] }
        Task {
            await loadAgent()
            for conversation in conversations.values where conversation.isLoaded || conversation.id == recent.last { await reload(conversation) }
        }
    }

    private func handle(_ message: Message) async {
        if outbox.remove(message.id) != nil { await store.remove(message.id, in: .outbox) }
        if held[message.threadId] != nil { held[message.threadId]?.append(message) }
        let isNew: Bool
        if let conversation = conversations[message.threadId] {
            isNew = !conversation.messages.contains { $0.id == message.id }
            if held[message.threadId] == nil { conversation.upsert(message) }
            findWaiting(in: conversation)
            if message.role == .agent, message.step != true { await keepCopy(of: conversation) }
        } else {
            isNew = true
            if message.questionCard?.status == .waiting, let id = message.questionCard?.id { waiting[message.threadId, default: []].insert(id) }
        }
        if let index = threads.firstIndex(where: { $0.id == message.threadId }) { threads[index].updatedAt = message.createdAt } else { await loadThreads() }
        guard isNew, message.role == .agent, message.step != true else { return }
        if message.questionCard?.status == .waiting || message.computerHelp.contains(where: { $0.status == "waiting" }) || !message.signInRequests.isEmpty {
            onMoment(.question(message))
        } else {
            onMoment(.reply(message))
        }
    }

    private func handle(_ turn: TurnEvent) {
        turns[turn.threadId] = turn.state == .idle ? nil : turn.state
        let conversation = conversations[turn.threadId]
        conversation?.turn = turn.state
        conversation?.step = turn.step
        guard turn.outcome == .failed else { return }
        let reason = turn.error ?? "The agent could not finish its reply."
        conversation?.addNote(reason, isError: true)
        onMoment(.failed(thread: turn.threadId, reason))
    }

    private func handle(_ event: ThreadEvent) {
        if let index = threads.firstIndex(where: { $0.id == event.threadId }) {
            if let title = event.title { threads[index].title = title }
            threads[index].titleIsPlaceholder = event.titleIsPlaceholder
        } else {
            threads.insert(ConversationThread(id: event.threadId, title: event.title, titleIsPlaceholder: event.titleIsPlaceholder, createdAt: event.createdAt ?? Date()), at: 0)
        }
    }

    private func handle(_ event: CompactionEvent) {
        guard let conversation = conversations[event.threadId] else { return }
        conversation.isCompacting = event.status == .started
        let isManual = event.trigger == "manual"
        switch event.status {
        case .started: break
        case .completed:
            let count = event.messagesCompacted ?? 0
            conversation.addNote("Conversation compacted\(event.idle == true ? " while idle" : "") — \(count) older message\(count == 1 ? "" : "s") summarized.")
        case .skipped: if isManual { conversation.addNote(event.detail ?? "Nothing to compact yet.") }
        case .failed: if isManual { conversation.addNote("Compaction failed: \(event.error ?? "unknown error")", isError: true) }
        }
    }

    private func handle(_ nack: Nack, for id: String) async {
        if nack.code == "rate_limited" {
            Task {
                try? await Task.sleep(for: .milliseconds(nack.retryAfterMs ?? 1000))
                if let message = outbox.unsent.first(where: { $0.id == id }) { await socket.send(message) }
            }
            return
        }
        outbox.fail(id, nack.explanation)
        guard let pending = outbox.messages.first(where: { $0.id == id }) else { return }
        await store.set(pending, id, in: .outbox)
        onMoment(.refused(pending))
    }

    private func forget(_ id: String) async {
        outbox.remove(id)
        await store.remove(id, in: .outbox)
    }

    // MARK: Voice

    public func startVoice(_ options: VoiceOptions) async -> Bool { await socket.startVoice(options) }
    public func stopVoice() async { await socket.stopVoice() }
    public func startDictation() async -> Bool { await socket.startDictation() }
    public func stopDictation(commit: Bool) async { await socket.stopDictation(commit: commit) }
    public func sendAudio(_ data: Data) async { await socket.sendAudio(data) }
}
