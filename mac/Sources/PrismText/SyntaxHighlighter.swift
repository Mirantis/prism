import Foundation

/// Finds comments, strings, numbers and keywords in code. It reads any language by the same few rules, so
/// a language needs only its comment signs and its words.
public enum SyntaxHighlighter {
    public struct Token { public let range: Range<String.Index>; public let role: InkRole }

    private struct Language {
        var line: [String] = ["//"]
        var block: (String, String)? = ("/*", "*/")
        var quotes: Set<Character> = ["\"", "'"]
        var words: Set<String> = []
    }

    /// Longer code stays plain, so one huge paste can't slow the layout down.
    private static let limit = 40_000

    public static func tokens(in code: String, language name: String?) -> [Token] {
        guard code.utf8.count < limit, let language = language(named: name) else { return [] }
        var tokens: [Token] = []
        var i = code.startIndex
        while i < code.endIndex {
            let rest = code[i...]
            let character = code[i]
            if language.line.contains(where: rest.hasPrefix) {
                let end = rest.firstIndex(where: \.isNewline) ?? code.endIndex
                tokens.append(Token(range: i..<end, role: .comment))
                i = end
            } else if let block = language.block, rest.hasPrefix(block.0) {
                let end = rest.dropFirst(block.0.count).range(of: block.1)?.upperBound ?? code.endIndex
                tokens.append(Token(range: i..<end, role: .comment))
                i = end
            } else if language.quotes.contains(character) {
                let end = endOfString(code, from: i)
                tokens.append(Token(range: i..<end, role: .string))
                i = end
            } else if character.isLetter || character == "_" || character == "$" || character == "@" {
                let end = rest.dropFirst().firstIndex { !($0.isLetter || $0.isNumber || $0 == "_") } ?? code.endIndex
                if language.words.contains(String(code[i..<end])) { tokens.append(Token(range: i..<end, role: .keyword)) }
                i = end
            } else if character.isASCII, character.isNumber {
                let word = rest.firstIndex { !($0.isLetter || $0.isNumber || $0 == "." || $0 == "_") } ?? code.endIndex
                let end = code[i..<word].range(of: "..")?.lowerBound ?? word
                tokens.append(Token(range: i..<end, role: .number))
                i = end
            } else {
                i = code.index(after: i)
            }
        }
        return tokens
    }

    /// A string ends at its quote, or at the end of the line, except one in backticks.
    private static func endOfString(_ code: String, from start: String.Index) -> String.Index {
        let quote = code[start]
        var i = code.index(after: start)
        while i < code.endIndex {
            let character = code[i]
            if character == "\\" {
                i = code.index(i, offsetBy: 2, limitedBy: code.endIndex) ?? code.endIndex
                continue
            }
            if character == quote { return code.index(after: i) }
            if character.isNewline, quote != "`" { return i }
            i = code.index(after: i)
        }
        return code.endIndex
    }

    private static func language(named name: String?) -> Language? {
        switch name?.lowercased() {
        case "swift": return Language(quotes: ["\""], words: swift)
        case "js", "jsx", "ts", "tsx", "javascript", "typescript", "mjs": return Language(quotes: ["\"", "'", "`"], words: script)
        case "rust", "rs": return Language(quotes: ["\""], words: rust)
        case "go", "golang": return Language(quotes: ["\"", "'", "`"], words: go)
        case "c", "h", "cpp", "c++", "cc", "hpp", "java", "kotlin", "kt", "cs", "csharp", "c#", "php", "scala", "dart":
            return Language(words: cLike)
        case "py", "python": return Language(line: ["#"], block: nil, words: python)
        case "rb", "ruby": return Language(line: ["#"], block: nil, words: ruby)
        case "sh", "bash", "zsh", "shell", "console", "dockerfile", "makefile":
            return Language(line: ["#"], block: nil, words: shell)
        case "yaml", "yml", "toml", "ini", "conf": return Language(line: ["#"], block: nil, words: ["true", "false", "null"])
        case "json", "jsonc", "json5": return Language(quotes: ["\""], words: ["true", "false", "null"])
        case "sql": return Language(line: ["--"], words: sql.union(sql.map { $0.uppercased() }))
        case "css", "scss": return Language(line: [], words: ["@media", "@import", "@keyframes", "@supports"])
        case "html", "xml", "svg": return Language(line: [], block: ("<!--", "-->"))
        default: return nil
        }
    }

    private static func words(_ text: String) -> Set<String> { Set(text.split(separator: " ").map(String.init)) }
    private static let swift = words("actor any as async await break case catch class continue default defer do else enum extension fallthrough false for func guard if import in init inout is let mutating nil nonisolated private public internal fileprivate open protocol return self Self some static struct subscript super switch throw throws true try typealias var where while @MainActor @State")
    private static let script = words("abstract as async await break case catch class const continue declare default delete do else enum export extends false finally for from function if implements import in instanceof interface let new null of private protected public readonly return static super switch this throw true try type typeof undefined var void while yield")
    private static let rust = words("as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while None Some Ok Err")
    private static let go = words("break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var")
    private static let cLike = words("abstract auto bool boolean break byte case catch char class const continue data default delete do double else enum extends extern false final finally float for fun function if implements import in include inline int interface internal long namespace new null nullptr object override package private protected public return short signed sizeof static string struct super switch template this throw throws true try typedef typename union unsigned using val var virtual void volatile when while")
    private static let python = words("and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield")
    private static let ruby = words("alias and begin break case class def do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require")
    private static let shell = words("case do done elif else esac export fi for function if in local return set then unset until while sudo echo cd exit FROM RUN COPY CMD ENTRYPOINT ENV WORKDIR ARG")
    private static let sql = words("add all alter and as asc between by case create default delete desc distinct drop else end exists foreign from group having in index inner insert into is join key left like limit not null on or order outer primary references right select set table then union unique update values view when where with")
}
