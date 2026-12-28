import Foundation
import PrismRuntime

/// Changes one member of a JSON object and leaves the rest of its text as the person wrote it.
struct SettingsText {
    private(set) var text: String

    /// `nil` when the text is not one JSON object.
    init?(_ text: String) {
        guard case .object = try? JSONDecoder().decode(JSONValue.self, from: Data(text.utf8)) else { return nil }
        self.text = text
    }

    static var empty: SettingsText { SettingsText("{}\n")! }

    mutating func set(_ key: String, to value: JSONValue?) {
        var bytes = Array(text.utf8)
        let members = Self.members(of: bytes)
        if let index = members.firstIndex(where: { $0.key == key }) {
            let member = members[index]
            if let value {
                bytes.replaceSubrange(member.value, with: Self.pretty(value))
            } else if index + 1 < members.count {
                bytes.removeSubrange(member.start..<members[index + 1].start)
            } else {
                bytes.removeSubrange((index > 0 ? members[index - 1].value.upperBound : member.start)..<member.value.upperBound)
            }
        } else if let value {
            let line = Array("\n  \(Self.quoted(key)): ".utf8) + Self.pretty(value)
            if let last = members.last {
                bytes.insert(contentsOf: Array(",".utf8) + line, at: last.value.upperBound)
            } else {
                let open = bytes.firstIndex(of: UInt8(ascii: "{"))!, close = bytes.lastIndex(of: UInt8(ascii: "}"))!
                bytes.replaceSubrange(open + 1..<close, with: line + Array("\n".utf8))
            }
        }
        text = String(decoding: bytes, as: UTF8.self)
    }

    private struct Member {
        let key: String
        let start: Int
        let value: Range<Int>
    }

    /// The members of the outer object. The text is known to be valid JSON.
    private static func members(of bytes: [UInt8]) -> [Member] {
        var result: [Member] = []
        var depth = 0
        var keyStart: Int?
        var key: String?
        var valueStart: Int?
        var end = 0
        var index = 0
        func finish() {
            if let start = keyStart, let name = key, let value = valueStart { result.append(Member(key: name, start: start, value: value..<end)) }
            (keyStart, key, valueStart) = (nil, nil, nil)
        }
        while index < bytes.count {
            let byte = bytes[index]
            if byte == UInt8(ascii: "\"") {
                let start = index
                index += 1
                while bytes[index] != UInt8(ascii: "\"") { index += bytes[index] == UInt8(ascii: "\\") ? 2 : 1 }
                index += 1
                if depth == 1, key == nil {
                    keyStart = start
                    key = try? JSONDecoder().decode(String.self, from: Data(bytes[start..<index]))
                } else if depth == 1, valueStart == nil {
                    valueStart = start
                }
                end = index
                continue
            }
            switch byte {
            case UInt8(ascii: "{"), UInt8(ascii: "["):
                if depth == 1, valueStart == nil { valueStart = index }
                depth += 1
                end = index + 1
            case UInt8(ascii: "}"), UInt8(ascii: "]"):
                depth -= 1
                if depth == 0 { finish() } else { end = index + 1 }
            case UInt8(ascii: ",") where depth == 1: finish()
            case UInt8(ascii: " "), UInt8(ascii: "\n"), UInt8(ascii: "\t"), UInt8(ascii: "\r"), UInt8(ascii: ":"), UInt8(ascii: ","): break
            default:
                if depth == 1, valueStart == nil { valueStart = index }
                end = index + 1
            }
            index += 1
        }
        return result
    }

    private static func quoted(_ text: String) -> String { String(decoding: try! JSONEncoder().encode(text), as: UTF8.self) }

    private static func pretty(_ value: JSONValue) -> [UInt8] {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        let text = String(decoding: try! encoder.encode(value), as: UTF8.self).replacing("\" : ", with: "\": ")
        return Array(text.replacing("\n", with: "\n  ").utf8)
    }
}
