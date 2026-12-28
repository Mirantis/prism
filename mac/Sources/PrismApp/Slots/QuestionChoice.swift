import Foundation
import PrismRuntime

/// What the person chose for one question, before it is sent.
struct QuestionChoice: Hashable {
    var options: [Int] = []
    var other = ""

    var isAnswered: Bool { !options.isEmpty || !other.allSatisfy(\.isWhitespace) }

    /// A question that takes one answer drops the text when an option is chosen, and the option when text is typed.
    mutating func toggle(_ option: Int, multiSelect: Bool) {
        guard multiSelect else {
            self = QuestionChoice(options: [option])
            return
        }
        if let index = options.firstIndex(of: option) { options.remove(at: index) } else { options = (options + [option]).sorted() }
    }

    mutating func type(_ text: String, multiSelect: Bool) {
        other = text
        if !multiSelect, !text.allSatisfy(\.isWhitespace) { options = [] }
    }

    var answer: QuestionCard.Answer {
        let text = other.trimmingCharacters(in: .whitespacesAndNewlines)
        return .init(options: options, other: text.isEmpty ? nil : text)
    }
}
