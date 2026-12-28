import Foundation

/// One block of a message, in reading order.
public struct MarkdownBlock: Sendable, Hashable {
    public enum Kind: Sendable, Hashable {
        case paragraph
        case heading(level: Int)
        /// `marker` is nil on the later paragraphs of an item.
        case listItem(marker: String?, depth: Int)
        case code(language: String?)
        case rule
        /// The first row is the header.
        case table(rows: [[AttributedString]])
        case image(url: URL, alt: String)
    }

    public var kind: Kind
    public var text: AttributedString
    public var isQuoted: Bool

    public init(kind: Kind, text: AttributedString = AttributedString(), isQuoted: Bool = false) {
        self.kind = kind
        self.text = text
        self.isQuoted = isQuoted
    }
}
