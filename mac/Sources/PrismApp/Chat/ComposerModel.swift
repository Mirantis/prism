import AppKit
import Observation
import PrismChat
import PrismRuntime
import UniformTypeIdentifiers

/// The message being written: its text, its files, and the command list that `/` opens.
@MainActor
@Observable
final class ComposerModel {
    struct File: Identifiable, Hashable {
        let id: UUID
        var name: String
        var attachment: Attachment?
        var error: String?
        var isUploading: Bool { attachment == nil && error == nil }
    }

    struct Draft: Codable, Sendable {
        var text: String
        var files: [Attachment]
    }

    /// Where a draft is kept.
    struct Place {
        let key: String
        let store: LocalStore
    }

    static let mostFiles = 100
    /// The runtime takes no larger file.
    static let largestFile = 10 * 1024 * 1024

    let app: AppModel
    var text = "" { didSet { if text != oldValue { textChanged() } } }
    private(set) var files: [File] = []
    /// What the person needs to know about the last action, such as why a message was not sent.
    var error: String?
    private var chosen = 0
    /// The list can get shorter while it shows.
    var selected: Int { min(chosen, max(commands.count - 1, 0)) }
    private var isListClosed = false
    private var thread: String?
    /// The store of the draft on the screen. It stays the same one when the app turns to another runtime.
    @ObservationIgnored private var store: LocalStore
    /// Files that still upload, or that failed, for a conversation that the person left. They come back with its draft.
    @ObservationIgnored private var left: [(file: File, place: Place)] = []
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored var focus: () -> Void = {}

    init(app: AppModel, newDraft: String = "new") {
        self.app = app
        self.newDraft = newDraft
        store = app.store
    }

    // MARK: Drafts

    /// The name of the draft that has no conversation yet.
    private let newDraft: String
    private var key: String { thread ?? newDraft }
    var place: Place { Place(key: key, store: store) }

    /// Shows the draft of a conversation.
    func load(_ thread: String?) {
        if saving != nil { saveNow() }
        left += files.filter { $0.attachment == nil }.map { ($0, place) }
        self.thread = thread
        store = app.store
        text = ""
        files = left.filter { isShown($0.place) }.map(\.file)
        left.removeAll { isShown($0.place) }
        error = nil
        saving?.cancel()
        saving = nil
        isUnsaved = false
        Task { [place] in
            guard let draft = await place.store.get(Draft.self, place.key, in: .draft), isShown(place), text.isEmpty else { return }
            text = draft.text
            files += draft.files.map { File(id: UUID(), name: $0.filename, attachment: $0) }
        }
    }

    private func isShown(_ place: Place) -> Bool { place.key == key && place.store === store }

    /// Goes on in a conversation with what the person already wrote.
    func move(to thread: String) {
        guard !text.isEmpty || !files.isEmpty else { return load(thread) }
        let old = place
        self.thread = thread
        saveNow()
        Task { await old.store.remove(old.key, in: .draft) }
    }

    private func textChanged() {
        chosen = 0
        isListClosed = false
        error = nil
        save()
    }

    /// True while the store does not have what this composer shows. Two windows can have the same conversation, and only the
    /// one that the person wrote in saves its draft.
    @ObservationIgnored private(set) var isUnsaved = false

    private func save() {
        isUnsaved = true
        saving?.cancel()
        saving = Task {
            try? await Task.sleep(for: .milliseconds(300))
            if !Task.isCancelled { saveNow() }
        }
    }

    /// The draft with its name. The draft is `nil` when nothing is written.
    var draft: (key: String, value: Draft?) {
        let draft = Draft(text: text, files: files.compactMap(\.attachment))
        return (key, draft.text.isEmpty && draft.files.isEmpty ? nil : draft)
    }

    func saveNow() {
        saving?.cancel()
        saving = nil
        Task { [draft, store] in
            await store.set(draft.value, draft.key, in: .draft)
            if saving == nil, self.draft.key == draft.key { isUnsaved = false }
        }
    }

    func clear() {
        text = ""
        files = []
        error = nil
        saveNow()
    }

    func restore(text: String, files: [Attachment], error: String?) {
        self.text = [text, self.text].filter { !$0.isEmpty }.joined(separator: "\n\n")
        self.files = files.map { File(id: UUID(), name: $0.filename, attachment: $0) } + self.files
        self.error = error
        saveNow()
        focus()
    }

    /// Adds dictated words to the end of the text.
    func insert(_ words: String) {
        text = Self.joined(text, words)
        focus()
    }

    /// Adds to a draft that the person left, and that can be on the screen again.
    func add(_ words: String = "", files: [Attachment] = [], to place: Place) {
        Task {
            await place.store.change(place.key, in: .draft, from: Draft(text: "", files: [])) { draft in
                draft.text = Self.joined(draft.text, words)
                draft.files += files
            }
            guard isShown(place) else { return }
            guard isUnsaved else { return load(thread) }
            text = Self.joined(text, words)
            self.files += files.map { File(id: UUID(), name: $0.filename, attachment: $0) }
            save()
        }
    }

    private nonisolated static func joined(_ text: String, _ words: String) -> String {
        text + (words.isEmpty || text.isEmpty || text.last?.isWhitespace == true ? "" : " ") + words
    }

    // MARK: Sending

    var isConnected: Bool { app.chat.status == .connected }
    var canSend: Bool {
        isConnected && !files.contains(where: \.isUploading)
            && (!text.allSatisfy(\.isWhitespace) || files.contains { $0.attachment != nil })
    }

    // MARK: Commands

    var commands: [SlashCommand] { isListClosed ? [] : app.chat.commands(matching: text) }

    func moveSelection(_ step: Int) {
        let count = commands.count
        if count > 0 { chosen = (selected + step + count) % count }
    }

    func select(_ index: Int) { chosen = index }
    func closeList() { isListClosed = true }

    func complete() {
        guard commands.indices.contains(selected) else { return }
        text = commands[selected].name + " "
        isListClosed = true
        focus()
    }

    // MARK: Files

    func add(_ urls: [URL]) {
        for url in urls {
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
            guard add(name: url.lastPathComponent, type: UTType(filenameExtension: url.pathExtension) ?? .data, size: size, { try await Self.read(url) }) else { return }
        }
    }

    func add(_ data: Data, name: String, type: UTType) { add(name: name, type: type, size: data.count) { data } }

    /// False when the message has no room for another file.
    @discardableResult
    private func add(name: String, type: UTType, size: Int, _ read: @escaping @Sendable () async throws -> Data) -> Bool {
        guard files.count < Self.mostFiles else {
            error = "A message can have \(Self.mostFiles) files."
            return false
        }
        var file = File(id: UUID(), name: name)
        if size > Self.largestFile { file.error = "The file is larger than \(Self.largestFile / 1024 / 1024) MB." }
        files.append(file)
        guard file.error == nil else { return true }
        Task { [id = file.id, thread, client = app.chat.client] in
            do {
                let attachment = try await client.upload(try await read(), name: name, type: type.preferredMIMEType ?? "application/octet-stream", thread: thread)
                if files.contains(where: { $0.id == id }) {
                    change(id) { $0.attachment = attachment }
                    save()
                } else if let index = left.firstIndex(where: { $0.file.id == id }) {
                    add(files: [attachment], to: left.remove(at: index).place)
                }
            } catch {
                change(id) { $0.error = error.localizedDescription }
                if let index = left.firstIndex(where: { $0.file.id == id }) { left[index].file.error = error.localizedDescription }
            }
        }
        return true
    }

    @concurrent private nonisolated static func read(_ url: URL) async throws -> Data {
        do { return try Data(contentsOf: url) } catch { throw RuntimeError(message: "The file could not be read.") }
    }

    func remove(_ id: UUID) {
        guard let index = files.firstIndex(where: { $0.id == id }) else { return }
        let file = files.remove(at: index)
        save()
        if let attachment = file.attachment { Task { try? await app.chat.client.deleteAttachment(attachment.id) } }
    }

    private func change(_ id: UUID, _ body: (inout File) -> Void) {
        if let index = files.firstIndex(where: { $0.id == id }) { body(&files[index]) }
    }

    /// Takes an image or files from the clipboard. False when it holds only text.
    func paste(from pasteboard: NSPasteboard) -> Bool {
        if let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL], !urls.isEmpty {
            add(urls)
            return true
        }
        guard pasteboard.string(forType: .string) == nil else { return false }
        if let png = pasteboard.data(forType: .png) {
            add(png, name: "Pasted image.png", type: .png)
        } else if let tiff = pasteboard.data(forType: .tiff), let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
            add(png, name: "Pasted image.png", type: .png)
        } else {
            return false
        }
        return true
    }
}
