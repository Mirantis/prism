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
    private struct Reference { weak var conversation: Conversation? }
    /// Each conversation that something uses: a window that shows it, or `recent`.
    @ObservationIgnored private var references: [String: Reference] = [:]
    /// The conversations used last stay ready, the newest at the end.
    @ObservationIgnored private var recent: [Conversation] = []
    @ObservationIgnored private var listening: Task<Void, Never>?
    /// The conversations being loaded again. Their events wait until the last of the reads ends, so an old page can't undo a new event.
    @ObservationIgnored private var held: [String: (reads: Int, messages: [Message])] = [:]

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

    @ObservationIgnored private var isStopped = false

    public func start() async {
        outbox = Outbox(await store.all(PendingMessage.self, in: .outbox).values.sorted { $0.message.createdAt < $1.message.createdAt })
        if agent == nil { agent = await store.get(AgentSummary.self, "agent", in: .state) }
        if threads.isEmpty { threads = await store.get([ConversationThread].self, "threads", in: .threads) ?? [] }
        guard !isStopped else { return }
        listening = Task { [weak self, events = socket.events] in
            for await event in events { await self?.handle(event) }
        }
        await socket.start()
        await loadAgent()
    }

    public func stop() async {
        isStopped = true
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
        let conversation = loaded(id) ?? make(id)
        recent.removeAll { $0 === conversation }
        recent.append(conversation)
        if recent.count > Self.mostRecent { recent.removeFirst() }
        return conversation
    }

    static let mostRecent = 12

    private func loaded(_ id: String) -> Conversation? { references[id]?.conversation }
    private var loaded: [Conversation] { references.values.compactMap(\.conversation) }

    private func make(_ id: String) -> Conversation {
        let conversation = Conversation(id: id)
        conversation.turn = turns[id] ?? .idle
        references = references.filter { $0.value.conversation != nil }
        references[id] = Reference(conversation: conversation)
        return conversation
    }

    /// Shows the copy on disk at once, then the runtime's newest page.
    public func open(_ id: String) async {
        let conversation = conversation(id)
        conversation.isOpened = true
        if !conversation.isLoaded, conversation.messages.isEmpty, let copy = await store.get([Message].self, id, in: .conversation), !conversation.isLoaded {
            conversation.load(copy, hasOlder: true)
            conversation.isLoaded = false
        }
        await reload(conversation)
    }

    func reload(_ conversation: Conversation) async {
        held[conversation.id, default: (0, [])].reads += 1
        defer { release(conversation) }
        guard let agent else { return }
        do {
            let page = try await client.thread(conversation.id, of: agent, limit: Conversation.pageSize)
            conversation.load(page.messages ?? [], hasOlder: (page.messages?.count ?? 0) >= Conversation.pageSize)
            for message in held[conversation.id]?.messages ?? [] { conversation.upsert(message) }
            findWaiting(in: conversation)
            await keepCopy(of: conversation)
        } catch {
            conversation.isMissing = (error as? RuntimeError)?.isMissing == true
            conversation.loadError = conversation.isMissing ? "This conversation no longer exists." : error.localizedDescription
        }
    }

    /// Ends a read. The events that waited go in with the last one.
    private func release(_ conversation: Conversation) {
        guard var entry = held[conversation.id] else { return }
        entry.reads -= 1
        guard entry.reads <= 0 else { return held[conversation.id] = entry }
        held[conversation.id] = nil
        for message in entry.messages { conversation.upsert(message) }
        if !entry.messages.isEmpty { findWaiting(in: conversation) }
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
        deliver(message)
        return message.id
    }

    /// Sends a message, or says why it can't go. The runtime closes the connection on a frame that is too large.
    private func deliver(_ message: Message) {
        guard message.content.utf16.count <= Outbox.longestText else {
            return outbox.fail(message.id, "The message is too long. The limit is \(Outbox.longestText.formatted()) characters.")
        }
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
        for message in conversation.messages.suffix(20) { ids.formUnion(message.requests.waiting) }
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
        for conversation in loaded {
            conversation.turn = turns[conversation.id] ?? .idle
            conversation.step = welcome.snapshot.turns.first { $0.threadId == conversation.id }?.step
        }
        waiting = Dictionary(grouping: welcome.snapshot.questionCards ?? [], by: \.threadId).mapValues { Set($0.map(\.id)) }
        for message in outbox.unsent { await socket.send(message) }
        guard !welcome.resumed else { return }
        let old = loaded.filter { $0.isLoaded || $0.isOpened }
        for conversation in old { held[conversation.id, default: (0, [])].reads += 1 }
        Task {
            await loadAgent()
            for conversation in old {
                await reload(conversation)
                release(conversation)
            }
        }
    }

    private func handle(_ message: Message) async {
        if outbox.remove(message.id) != nil { await store.remove(message.id, in: .outbox) }
        held[message.threadId]?.messages.append(message)
        let isNew: Bool
        if let conversation = loaded(message.threadId) {
            isNew = !message.isAnswered && !conversation.messages.contains { $0.id == message.id }
            if held[message.threadId] == nil { conversation.upsert(message) }
            findWaiting(in: conversation)
            if message.role == .agent, message.step != true { await keepCopy(of: conversation) }
        } else {
            isNew = !message.isAnswered
            let requests = message.requests
            let open = (waiting[message.threadId] ?? []).subtracting(requests.closed).union(requests.waiting)
            waiting[message.threadId] = open.isEmpty ? nil : open
        }
        if let index = threads.firstIndex(where: { $0.id == message.threadId }) {
            threads[index].updatedAt = max(threads[index].updatedAt, message.createdAt)
        } else { await loadThreads() }
        guard isNew, message.role == .agent, message.step != true else { return }
        if message.questionCard?.status == .waiting || message.computerHelp.contains(where: { $0.status == "waiting" }) || !message.signInRequests.isEmpty {
            onMoment(.question(message))
        } else {
            onMoment(.reply(message))
        }
    }

    private func handle(_ turn: TurnEvent) {
        turns[turn.threadId] = turn.state == .idle ? nil : turn.state
        let conversation = loaded(turn.threadId)
        conversation?.turn = turn.state
        conversation?.step = turn.step
        if turn.outcome == .cancelled { conversation?.stoppedAfter = conversation?.messages.last?.id }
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
        guard let conversation = loaded(event.threadId) else { return }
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

extension Message {
    /// The questions and the requests for help in this message, by whether they still wait for the person.
    var requests: (waiting: Set<String>, closed: Set<String>) {
        let all = (questionCard.map { [($0.id, $0.status == .waiting)] } ?? []) + computerHelp.map { ($0.id, $0.status == "waiting") }
        return (Set(all.filter(\.1).map(\.0)), Set(all.filter { !$0.1 }.map(\.0)))
    }

    /// The runtime sends a message again when somebody answers its card or presses its button.
    var isAnswered: Bool { !requests.closed.isEmpty && requests.waiting.isEmpty || generatedUI?.pressed != nil }
}
