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

    static let mostFiles = 100

    let app: AppModel
    var text = "" { didSet { if text != oldValue { textChanged() } } }
    private(set) var files: [File] = []
    /// What the person needs to know about the last action, such as why a message was not sent.
    var error: String?
    private(set) var selected = 0
    private var isListClosed = false
    private var thread: String?
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored var focus: () -> Void = {}

    init(app: AppModel, newDraft: String = "new") {
        self.app = app
        self.newDraft = newDraft
    }

    // MARK: Drafts

    /// The name of the draft that has no conversation yet.
    private let newDraft: String
    private var key: String { thread ?? newDraft }

    /// Shows the draft of a conversation.
    func load(_ thread: String?) {
        if saving != nil { saveNow() }
        self.thread = thread
        text = ""
        files = []
        error = nil
        saving?.cancel()
        saving = nil
        isUnsaved = false
        Task {
            guard let draft = await app.store.get(Draft.self, key, in: .draft), self.thread == thread, text.isEmpty else { return }
            text = draft.text
            files += draft.files.map { File(id: UUID(), name: $0.filename, attachment: $0) }
        }
    }

    /// Goes on in a conversation with what the person already wrote.
    func move(to thread: String) {
        guard !text.isEmpty || !files.isEmpty else { return load(thread) }
        let old = key
        self.thread = thread
        saveNow()
        Task { await app.store.remove(old, in: .draft) }
    }

    private func textChanged() {
        selected = 0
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
        Task { [draft, store = app.store] in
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
        text += (text.isEmpty || text.last?.isWhitespace == true ? "" : " ") + words
        focus()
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
        if count > 0 { selected = (selected + step + count) % count }
    }

    func select(_ index: Int) { selected = index }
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
            guard let data = try? Data(contentsOf: url) else {
                files.append(File(id: UUID(), name: url.lastPathComponent, error: "The file could not be read."))
                continue
            }
            add(data, name: url.lastPathComponent, type: UTType(filenameExtension: url.pathExtension) ?? .data)
        }
    }

    func add(_ data: Data, name: String, type: UTType) {
        guard files.count < Self.mostFiles else {
            error = "A message can have \(Self.mostFiles) files."
            return
        }
        let file = File(id: UUID(), name: name)
        files.append(file)
        Task {
            do {
                let attachment = try await app.chat.client.upload(data, name: name, type: type.preferredMIMEType ?? "application/octet-stream", thread: thread)
                change(file.id) { $0.attachment = attachment }
                save()
            } catch {
                change(file.id) { $0.error = error.localizedDescription }
            }
        }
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
