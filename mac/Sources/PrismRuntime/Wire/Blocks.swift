import Foundation

public struct Person: Codable, Sendable, Hashable {
    public let id: String
    public let name: String
}

public struct QuestionCard: Codable, Sendable, Hashable, Identifiable {
    public enum Status: String, Codable, Sendable { case waiting, answered, answeredInChat = "answered_in_chat" }

    public struct Option: Codable, Sendable, Hashable {
        public let label: String
        public let detail: String?
    }

    public struct Question: Codable, Sendable, Hashable {
        public let text: String
        public let header: String?
        public let options: [Option]
        public let recommended: String?
        public let allowOther: Bool
        public let multiSelect: Bool
    }

    public struct Answer: Codable, Sendable, Hashable {
        /// Indexes into the question's options.
        public var options: [Int]
        public var other: String?

        public init(options: [Int] = [], other: String? = nil) {
            self.options = options
            self.other = other
        }

        public var isBlank: Bool { options.isEmpty && (other ?? "").isEmpty }
    }

    public let id: String
    public let status: Status
    public let intro: String?
    public let otherMaxLength: Int
    public let questions: [Question]
    public let answers: [Answer]?
    public let answeredBy: Person?
}

public struct CodingAgentSignInRequest: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let agent: String
    public let status: String
}

public struct ComputerHelp: Codable, Sendable, Hashable, Identifiable {
    public let id: String
    public let reason: String
    public let credentials: Bool?
    /// `both`, or `password` for the second step of a sign-in.
    public let credentialFields: String?
    public let site: String?
    public let computerId: String?
    public let threadId: String?
    public let status: String

    public var computer: String { computerId ?? ComputerSummary.localID }
}

/// The components an agent or an extension chose to show.
public struct GeneratedUI: Codable, Sendable, Hashable, Identifiable {
    public struct Press: Codable, Sendable, Hashable {
        public let elementId: String
        public let label: String
        public let by: Person?
    }

    public struct Field: Codable, Sendable, Hashable {
        public let label: String
        public let value: String
    }

    public struct Chart: Codable, Sendable, Hashable {
        public enum Kind: String, Codable, Sendable { case bar, line, area, pie }
        public struct Series: Codable, Sendable, Hashable {
            public let name: String
            public let values: [Double]
        }
        public let kind: Kind
        public let title: String
        public let xLabel: String?
        public let yLabel: String?
        public let categories: [String]
        public let series: [Series]
    }

    public struct ComparisonOption: Codable, Sendable, Hashable {
        public let title: String
        public let values: [String]
    }

    public struct ChecklistItem: Codable, Sendable, Hashable {
        public let text: String
        public let done: Bool
    }

    public enum Element: Sendable, Hashable {
        case card(title: String?, children: [String])
        case heading(String)
        case text(String)
        case fields([Field])
        case table(columns: [String], rows: [[String]])
        case chart(Chart)
        case comparison(rows: [String], options: [ComparisonOption])
        case checklist([ChecklistItem])
        case image(attachment: String, alt: String)
        case note(String)
        case divider
        case actions([String])
        case linkButton(label: String, url: URL)
        case button(label: String, style: String?)
        /// A type this version does not know. It is drawn as nothing.
        case unknown(String)
    }

    public let id: String
    public let version: Int
    public let root: String
    public let elements: [String: Element]
    public let pressed: Press?

    private enum CodingKeys: String, CodingKey { case type, id, version, root, elements, pressed }

    /// Fails for another version and for a tree with a missing or repeated element, so the client shows the
    /// message's text.
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        version = try container.decode(Int.self, forKey: .version)
        root = try container.decode(String.self, forKey: .root)
        elements = try container.decode([String: Element].self, forKey: .elements)
        pressed = try container.decodeIfPresent(Press.self, forKey: .pressed)
        guard version == 1, isTree else {
            throw DecodingError.dataCorruptedError(forKey: .elements, in: container, debugDescription: "Not a version 1 tree")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode("generated_ui", forKey: .type)
        try container.encode(id, forKey: .id)
        try container.encode(version, forKey: .version)
        try container.encode(root, forKey: .root)
        try container.encode(elements, forKey: .elements)
        try container.encodeIfPresent(pressed, forKey: .pressed)
    }

    private var isTree: Bool {
        var seen: Set<String> = []
        func visit(_ id: String) -> Bool {
            guard let element = elements[id], seen.insert(id).inserted else { return false }
            switch element {
            case .card(_, let children), .actions(let children): return children.allSatisfy(visit)
            default: return true
            }
        }
        return visit(root)
    }
}

extension GeneratedUI.Element: Codable {
    private enum CodingKeys: String, CodingKey { case type, props, children }
    private struct Text: Codable { let text: String }
    private struct Title: Codable { let title: String? }
    private struct Fields: Codable { let fields: [GeneratedUI.Field] }
    private struct Table: Codable { let columns: [String]; let rows: [[String]] }
    private struct Comparison: Codable { let rows: [String]; let options: [GeneratedUI.ComparisonOption] }
    private struct Checklist: Codable { let items: [GeneratedUI.ChecklistItem] }
    private struct Image: Codable { let attachment: String; let alt: String }
    private struct Link: Codable { let label: String; let url: String }
    private struct Button: Codable { let label: String; let style: String? }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        func props<T: Decodable>(_ type: T.Type) throws -> T { try container.decode(type, forKey: .props) }
        func check(_ condition: Bool, _ reason: String) throws {
            if !condition { throw DecodingError.dataCorruptedError(forKey: .props, in: container, debugDescription: reason) }
        }
        let type = try container.decode(String.self, forKey: .type)
        switch type {
        case "Card":
            self = .card(title: try container.decodeIfPresent(Title.self, forKey: .props)?.title,
                         children: try container.decode([String].self, forKey: .children))
        case "Heading": self = .heading(try props(Text.self).text)
        case "Text": self = .text(try props(Text.self).text)
        case "Fields": self = .fields(try props(Fields.self).fields)
        case "Table":
            let table = try props(Table.self)
            try check(table.rows.allSatisfy { $0.count == table.columns.count }, "A row needs one cell per column")
            self = .table(columns: table.columns, rows: table.rows)
        case "Chart":
            let chart = try props(GeneratedUI.Chart.self)
            try check(!chart.categories.isEmpty && !chart.series.isEmpty, "An empty chart")
            try check(chart.series.allSatisfy { $0.values.count == chart.categories.count }, "A series needs one value per category")
            self = .chart(chart)
        case "Comparison":
            let comparison = try props(Comparison.self)
            try check(comparison.options.allSatisfy { $0.values.count == comparison.rows.count }, "An option needs one value per row")
            self = .comparison(rows: comparison.rows, options: comparison.options)
        case "Checklist": self = .checklist(try props(Checklist.self).items)
        case "Image":
            let image = try props(Image.self)
            self = .image(attachment: image.attachment, alt: image.alt)
        case "Note": self = .note(try props(Text.self).text)
        case "Divider": self = .divider
        case "Actions": self = .actions(try container.decode([String].self, forKey: .children))
        case "LinkButton":
            let link = try props(Link.self)
            guard let url = URL(string: link.url), url.scheme == "https" else {
                throw DecodingError.dataCorruptedError(forKey: .props, in: container, debugDescription: "Not an https URL")
            }
            self = .linkButton(label: link.label, url: url)
        case "Button":
            let button = try props(Button.self)
            self = .button(label: button.label, style: button.style)
        default: self = .unknown(type)
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        func write(_ type: String, _ props: (any Encodable)? = nil, _ children: [String]? = nil) throws {
            try container.encode(type, forKey: .type)
            if let props { try container.encode(props, forKey: .props) }
            try container.encodeIfPresent(children, forKey: .children)
        }
        switch self {
        case .card(let title, let children): try write("Card", Title(title: title), children)
        case .heading(let text): try write("Heading", Text(text: text))
        case .text(let text): try write("Text", Text(text: text))
        case .fields(let fields): try write("Fields", Fields(fields: fields))
        case .table(let columns, let rows): try write("Table", Table(columns: columns, rows: rows))
        case .chart(let chart): try write("Chart", chart)
        case .comparison(let rows, let options): try write("Comparison", Comparison(rows: rows, options: options))
        case .checklist(let items): try write("Checklist", Checklist(items: items))
        case .image(let attachment, let alt): try write("Image", Image(attachment: attachment, alt: alt))
        case .note(let text): try write("Note", Text(text: text))
        case .divider: try write("Divider")
        case .actions(let children): try write("Actions", nil, children)
        case .linkButton(let label, let url): try write("LinkButton", Link(label: label, url: url.absoluteString))
        case .button(let label, let style): try write("Button", Button(label: label, style: style))
        case .unknown(let type): try write(type)
        }
    }
}

extension GeneratedUI {
    /// The title of its card, its chart or its first heading.
    public var title: String? { firstTitle(under: root) }

    private func firstTitle(under id: String) -> String? {
        switch elements[id] {
        case .card(let title, let children): title ?? children.lazy.compactMap { self.firstTitle(under: $0) }.first
        case .heading(let text): text
        case .chart(let chart): chart.title
        default: nil
        }
    }
}
