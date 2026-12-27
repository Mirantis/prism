import CoreText
import Foundation
import PrismRuntime

/// One row of a conversation, and everything its layout depends on.
public struct TranscriptRow: Sendable, Hashable, Identifiable {
    public enum Kind: Sendable, Hashable {
        case message(Message, Delivery)
        /// A line the app wrote itself, such as a command's result.
        case note(String, isError: Bool)
        case day(String)
        case working(queued: Bool)
        case caption(own: Bool, String)
        /// The page of an extension.
        case page(GeneratedUI)
    }

    public enum Delivery: Sendable, Hashable { case stored, sending, failed(String) }

    /// Who wrote a message, from this person's side.
    public enum Side: Sendable, Hashable { case own, other(String), agent }

    public let id: String
    public var kind: Kind
    public var side: Side
    public var time: String
    /// The parts that the person opened.
    public var open: Set<String>
    /// True for a message's UI in a window of its own, which has no steps and no time under it.
    public var isAlone = false

    public init(id: String, kind: Kind, side: Side = .agent, time: String = "", open: Set<String> = []) {
        self.id = id
        self.kind = kind
        self.side = side
        self.time = time
        self.open = open
    }

    public var message: Message? { if case .message(let message, _) = kind { message } else { nil } }

    /// The text of a row that has no message.
    public var label: String? { if case .day(let title) = kind { title } else { nil } }

    /// Why the message was not sent.
    public var failure: String? { if case .message(_, .failed(let reason)) = kind { reason } else { nil } }

    /// What VoiceOver says before the text.
    public var speaker: String {
        switch (kind, side) {
        case (.message, .own), (.caption(own: true, _), _): "You"
        case (.message, .other(let name)): name
        case (.message, .agent), (.caption, _): "Agent"
        case (.note(_, let isError), _): isError ? "Error" : "Note"
        case (.day, _), (.working, _), (.page, _): ""
        }
    }

    public func layout(width: CGFloat, style: TextStyle, measured: [String: CGFloat] = [:]) -> RowLayout {
        RowLayout(width: width, style: style, measured: measured) { row in
            row.space(style.rowPadding)
            switch kind {
            case .message(let message, let delivery): compose(message, delivery, in: &row)
            case .note(let text, let isError): composeNote(text, isError: isError, in: &row)
            case .day(let day):
                row.space(4)
                row.centeredRule(day)
            case .working(let queued): row.slot("working", .working(queued: queued), height: 22)
            case .page(let ui): row.add(ui, pressable: false)
            case .caption(let own, let text):
                row.inset(left: own ? width * 0.2 : 0) { $0.place($0.style.plain(text, size: style.bodySize, ink: .secondary)) }
            }
            row.space(style.rowPadding)
        }
    }

    private func composeNote(_ text: String, isError: Bool, in row: inout RowComposer) {
        let isBlock = text.trimmingCharacters(in: .whitespacesAndNewlines).contains("\n")
        if isError || isBlock {
            row.box(isError ? .errorNote : .card, padding: CGSize(width: 14, height: 10), align: isBlock ? .fill : .leading) {
                $0.add(MarkdownParser.blocks(text), ink: isError ? .err : .body)
            }
        } else {
            row.centered(text)
        }
    }

    private func compose(_ message: Message, _ delivery: Delivery, in row: inout RowComposer) {
        row.attachments = message.attachments ?? []
        switch side {
        case .own: composeOwn(message, delivery, in: &row)
        case .other(let name): composeOther(message, name: name, in: &row)
        case .agent: composeReply(message, in: &row)
        }
    }

    private func composeOwn(_ message: Message, _ delivery: Delivery, in row: inout RowComposer) {
        row.addFiles(message, align: .trailing)
        if message.hasText {
            let room = row.width * 0.18
            row.inset(left: room) {
                $0.box(.ownBubble, padding: CGSize(width: 14, height: 9), align: .trailing) {
                    $0.add(MarkdownParser.blocks(message.content, keepsLines: true), ink: .onAccent)
                }
            }
        }
        row.space(5)
        guard case .failed(let reason) = delivery else {
            row.label(delivery == .sending ? "Sending…" : time, size: row.style.captionSize, ink: .faint, align: .trailing)
            return
        }
        row.failure(reason, message: message.id)
    }

    private func composeOther(_ message: Message, name: String, in row: inout RowComposer) {
        row.labels([(name, true, false, .strong), (time, false, false, .faint)], size: row.style.labelSize)
        row.space(5)
        row.addFiles(message)
        guard message.hasText else { return }
        row.inset(left: 0, right: row.width * 0.15) {
            $0.box(.otherBubble, padding: CGSize(width: 14, height: 9), align: .leading) { $0.add(MarkdownParser.blocks(message.content, keepsLines: true)) }
        }
    }

    private func composeReply(_ message: Message, in row: inout RowComposer) {
        if let label = message.origin {
            row.labels([(label, true, false, .secondary)], size: row.style.captionSize)
            row.space(6)
        }
        let start = row.y
        func gap(_ row: inout RowComposer) { if row.y > start { row.space(8) } }
        let reasoning = message.reasoning
        if !reasoning.isEmpty { row.addReasoning(reasoning, id: message.id, open: open) }
        let cards = Cards(message)
        if cards.isEmpty, message.hasText {
            gap(&row)
            row.add(MarkdownParser.blocks(message.content), ink: message.step == true ? .secondary : .body)
        }
        for help in cards.help {
            gap(&row)
            row.slot("help:" + help.id, .help(help), height: 96)
        }
        for request in cards.signIns {
            gap(&row)
            row.slot("signin:" + request.id, .signIn(request), height: 96)
        }
        if let card = cards.question {
            gap(&row)
            row.slot("question:" + card.id, .question(card), height: 220)
        }
        if let ui = cards.ui {
            gap(&row)
            row.add(ui, attachments: message.attachments ?? [])
        }
        if message.attachments?.contains(where: { $0.inline != true }) == true {
            gap(&row)
            row.addFiles(message)
        }
        if let calls = message.toolCalls, !calls.isEmpty, !isAlone {
            gap(&row)
            row.addToolCalls(calls, id: message.id, open: open)
        }
        guard message.step != true, !isAlone else { return }
        row.space(6)
        row.footer(time, copies: cards.isEmpty && message.hasText ? message.id : nil, opens: cards.ui == nil ? nil : message.id)
    }

    /// A card says what its message's text says, so the text is not shown beside it.
    private struct Cards {
        let help: [ComputerHelp]
        let signIns: [CodingAgentSignInRequest]
        let question: QuestionCard?
        let ui: GeneratedUI?
        var isEmpty: Bool { help.isEmpty && signIns.isEmpty && question == nil && ui == nil }

        init(_ message: Message) {
            guard message.blocks?.isEmpty == false else {
                (help, signIns, question, ui) = ([], [], nil, nil)
                return
            }
            (help, signIns, question, ui) = (message.computerHelp, message.signInRequests, message.questionCard, message.generatedUI)
        }
    }
}

extension Message {
    public var hasText: Bool { content.contains { !$0.isWhitespace } }

    /// What started a message that no person asked for in this conversation.
    var origin: String? {
        switch triggeredBy {
        case .heartbeat: "Heartbeat"
        case .cronTask: "Scheduled task"
        case .goal: "Goal"
        case .webhook: "Webhook"
        default: nil
        }
    }
}

extension RowComposer {
    mutating func addFiles(_ message: Message, align: Alignment = .leading) {
        let files = (message.attachments ?? []).filter { $0.inline != true }
        for file in files {
            if file.category == .image, file.expired != true {
                addImage(file, align: align)
            } else {
                addFileCard(file, align: align)
            }
            y += 6
        }
    }

    private mutating func addFileCard(_ file: Attachment, align: Alignment) {
        let top = y
        let icon = file.isVideo ? "film" : file.category == .pdf ? "doc.richtext" : "doc.text"
        let size = ByteCountFormatter.string(fromByteCount: Int64(file.sizeBytes), countStyle: .file)
        let mark = lines.count
        box(.card, padding: CGSize(width: 12, height: 9), align: align) { column in
            let side = column.style.bodySize * 1.6
            column.decorate(.symbol(icon, .accent), CGRect(x: column.left, y: column.y + 3, width: side, height: side))
            column.inset(left: side + 10, right: max(0, column.width - side - 270)) {
                $0.label(file.filename, size: $0.style.labelSize, bold: true, ink: .strong)
                $0.y += 2
                $0.label(file.expired == true ? "No longer available" : size, size: $0.style.captionSize, ink: .secondary)
            }
        }
        guard file.expired != true, let frame = decorations.last(where: { $0.kind == .card })?.rect, mark < lines.count else { return }
        act("file:" + file.id, "Open \(file.filename)", CGRect(x: frame.minX, y: top, width: frame.width, height: y - top))
    }

    /// The time of a reply, with a button that copies its text or opens its UI in a window.
    mutating func footer(_ time: String, copies text: String?, opens ui: String?) {
        let rect = label(time, size: style.captionSize, ink: .faint)
        let icon = CGRect(x: rect.maxX + 8, y: rect.minY + 1, width: rect.height - 2, height: rect.height - 2)
        if let text {
            decorate(.symbol("square.on.square", .faint), icon)
            act("copy-message:" + text, "Copy reply", icon.insetBy(dx: -6, dy: -6))
        } else if let ui {
            decorate(.symbol("macwindow", .faint), icon)
            act("open-ui:" + ui, "Open in its own window", icon.insetBy(dx: -6, dy: -6))
        }
    }

    /// Why a message was not sent, with what the person can do about it.
    mutating func failure(_ reason: String, message id: String) {
        let size = style.captionSize
        let top = y
        let edit = label("Edit", size: size, bold: true, ink: .link, align: .trailing)
        y = top
        var retry = CGRect.zero
        inset(left: 0, right: edit.width + 12) { retry = $0.label("Retry", size: size, bold: true, ink: .link, align: .trailing) }
        y = top
        inset(left: 0, right: edit.width + retry.width + 24) { $0.label(reason, size: size, ink: .err, align: .trailing) }
        act("edit:" + id, "Edit", edit.insetBy(dx: -5, dy: -5))
        act("retry:" + id, "Retry", retry.insetBy(dx: -5, dy: -5))
    }

    mutating func centeredRule(_ title: String) {
        let size = style.captionSize
        let textWidth = measure(title, size: size)
        let x = (width - textWidth) / 2
        var rect = CGRect.zero
        inset(left: x) { rect = $0.label(title, size: size, bold: true, ink: .secondary) }
        decorate(.rule, CGRect(x: left, y: rect.midY, width: x - 12, height: 1))
        decorate(.rule, CGRect(x: rect.maxX + 12, y: rect.midY, width: width - x - textWidth - 12, height: 1))
    }

    /// A short aside in the middle of the column.
    mutating func centered(_ text: String) {
        let size = style.labelSize
        let blocks = MarkdownParser.blocks(text)
        let plain = blocks.map { String($0.text.characters) }.joined(separator: " ")
        let textWidth = measure(plain, size: size)
        inset(left: max(0, (width - textWidth) / 2)) { $0.place($0.style.plain(plain, size: size, ink: .secondary)) }
    }

    private func measure(_ text: String, size: CGFloat) -> CGFloat {
        ceil(CTLineGetTypographicBounds(CTLineCreateWithAttributedString(style.plain(text, size: size, bold: true)), nil, nil, nil))
    }
}
