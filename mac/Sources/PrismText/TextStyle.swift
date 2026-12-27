import CoreText
import Foundation

/// A colour by its purpose. The view resolves it when it draws, so a change of theme needs no new layout.
public enum InkRole: Int, Sendable, CaseIterable {
    case body, strong, secondary, faint, link, code, accent, onAccent
    case ok, err, warn, info
    case keyword, string, comment, number
}

/// The fonts and sizes of the transcript's text.
public struct TextStyle: Sendable, Hashable {
    public var scale: CGFloat
    public var baseSize: CGFloat
    public var baseCodeSize: CGFloat
    /// Extra space between lines, as a share of the text size.
    public var lineHeight: CGFloat
    /// Family names. An empty name is the system's own font.
    public var family: String
    public var codeFamily: String
    public var ligatures: Bool
    public var compact: Bool

    public init(scale: CGFloat = 1, baseSize: CGFloat = 14, baseCodeSize: CGFloat = 12.5, lineHeight: CGFloat = 0.32,
                family: String = "", codeFamily: String = "", ligatures: Bool = true, compact: Bool = false) {
        self.scale = scale
        self.baseSize = baseSize
        self.baseCodeSize = baseCodeSize
        self.lineHeight = lineHeight
        self.family = family
        self.codeFamily = codeFamily
        self.ligatures = ligatures
        self.compact = compact
    }

    public var bodySize: CGFloat { baseSize * scale }
    public var codeSize: CGFloat { baseCodeSize * scale }
    public var captionSize: CGFloat { 11 * scale }
    public var labelSize: CGFloat { 12 * scale }
    var blockSpacing: CGFloat { bodySize * (compact ? 0.55 : 0.75) }
    /// The space around a message.
    public var rowPadding: CGFloat { compact ? 7 : 12 }

    func headingSize(_ level: Int) -> CGFloat { bodySize * [1.43, 1.21, 1.07][min(max(level, 1), 3) - 1] }

    func font(size: CGFloat, bold: Bool = false, italic: Bool = false, mono: Bool = false) -> CTFont {
        FontCache.shared.font(.init(family: mono ? codeFamily : family, size: size, bold: bold, italic: italic, mono: mono))
    }
}

/// Layout runs on several threads and asks for the same few fonts for every run of text.
private final class FontCache: @unchecked Sendable {
    struct Key: Hashable {
        let family: String
        let size: CGFloat
        let bold: Bool
        let italic: Bool
        let mono: Bool
    }

    static let shared = FontCache()
    private let lock = NSLock()
    private var fonts: [Key: CTFont] = [:]

    func font(_ key: Key) -> CTFont {
        lock.withLock {
            if let font = fonts[key] { return font }
            let font = make(key)
            fonts[key] = font
            return font
        }
    }

    private func make(_ key: Key) -> CTFont {
        var base = CTFontCreateUIFontForLanguage(key.mono ? .userFixedPitch : .system, key.size, nil)!
        if !key.family.isEmpty {
            let named = CTFontDescriptorCreateWithAttributes([kCTFontFamilyNameAttribute: key.family] as CFDictionary)
            if CTFontDescriptorCreateMatchingFontDescriptor(named, [kCTFontFamilyNameAttribute] as NSSet) != nil {
                base = CTFontCreateWithFontDescriptor(named, key.size, nil)
            }
        }
        var traits: CTFontSymbolicTraits = []
        if key.bold { traits.insert(.traitBold) }
        if key.italic { traits.insert(.traitItalic) }
        guard !traits.isEmpty else { return base }
        return CTFontCreateCopyWithSymbolicTraits(base, key.size, nil, traits, traits) ?? base
    }
}

extension NSAttributedString.Key {
    static let ink = NSAttributedString.Key("PrismInk")
    static let codeSpan = NSAttributedString.Key("PrismCodeSpan")
    static let strike = NSAttributedString.Key("PrismStrike")
    static let target = NSAttributedString.Key("PrismLink")
    static let ctFont = NSAttributedString.Key(kCTFontAttributeName as String)
    static let contextInk = NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String)
    static let ctKern = NSAttributedString.Key(kCTKernAttributeName as String)
    static let ctLigature = NSAttributedString.Key(kCTLigatureAttributeName as String)
}

extension TextStyle {
    /// Plain text in one font and colour.
    func plain(_ text: String, size: CGFloat, bold: Bool = false, mono: Bool = false, ink: InkRole = .body) -> NSAttributedString {
        NSAttributedString(string: text, attributes: attributes(size: size, bold: bold, mono: mono, ink: ink))
    }

    private func attributes(size: CGFloat, bold: Bool = false, italic: Bool = false, mono: Bool = false, ink: InkRole)
        -> [NSAttributedString.Key: Any] {
        var result: [NSAttributedString.Key: Any] = [
            .ctFont: font(size: size, bold: bold, italic: italic, mono: mono), .ink: ink.rawValue, .contextInk: true,
        ]
        if mono && !ligatures { result[.ctLigature] = 0 }
        return result
    }

    /// Converts parsed inline Markdown to the attributes the layout and the painter read.
    func attributed(_ text: AttributedString, size: CGFloat, bold: Bool = false, mono: Bool = false,
                    ink: InkRole = .body) -> NSAttributedString {
        let result = NSMutableAttributedString()
        for run in text.runs {
            let intent = run.inlinePresentationIntent ?? []
            let isCode = mono || intent.contains(.code)
            let isBold = bold || intent.contains(.stronglyEmphasized)
            var role = ink
            if isBold && ink == .body { role = .strong }
            if run.link != nil, ink != .onAccent { role = .link }
            var attributes = attributes(size: isCode && !mono ? size * 0.9 : size, bold: isBold,
                                        italic: intent.contains(.emphasized), mono: isCode, ink: role)
            if intent.contains(.code) && !mono {
                attributes[.codeSpan] = true
                if result.length > 0 { result.addAttribute(.ctKern, value: 3, range: NSRange(location: result.length - 1, length: 1)) }
            }
            if intent.contains(.strikethrough) { attributes[.strike] = true }
            if let link = run.link { attributes[.target] = link }
            result.append(NSAttributedString(string: String(text[run.range].characters), attributes: attributes))
            if attributes[.codeSpan] != nil { result.addAttribute(.ctKern, value: 3, range: NSRange(location: result.length - 1, length: 1)) }
        }
        return result
    }

    /// Code with the colours of its language's words, strings, numbers and comments.
    func highlighted(_ code: String, language: String?) -> NSAttributedString {
        let result = NSMutableAttributedString(attributedString: plain(code, size: codeSize, mono: true))
        for token in SyntaxHighlighter.tokens(in: code, language: language) {
            result.addAttribute(.ink, value: token.role.rawValue, range: NSRange(token.range, in: code))
        }
        return result
    }
}
