import PrismGeneratedUI
import PrismRuntime
import PrismUI
import SwiftUI

/// Questions from the agent. While the card waits it shows one question at a time.
struct QuestionCardView: View {
    let card: QuestionCard
    let viewer: Viewer?
    let send: ([QuestionCard.Answer]) async throws -> Void
    @State private var isOpen = false
    /// The person chose something here and did not send it.
    @State private var hasUnsent = false
    @Environment(\.theme) private var theme

    var body: some View {
        Group { if card.status == .waiting { QuestionForm(card: card, hasUnsent: $hasUnsent, send: send) } else { closed } }
            .padding(16)
            .background(theme.card.color, in: .rect(cornerRadius: 14))
            .overlay { RoundedRectangle(cornerRadius: 14).stroke(theme.border.color) }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Question")
    }

    private var closed: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: isInChat ? "bubble.left" : "checkmark.circle.fill").foregroundStyle(isInChat ? theme.secondary.color : theme.ok.color)
                Text(title).fontWeight(.semibold).foregroundStyle(theme.strong.color)
                Spacer()
                PressButton("question-toggle", isOpen ? "Hide Questions" : "Show Questions") { isOpen.toggle() }.buttonStyle(.borderless).font(.callout)
            }
            .control("question-status", title, value: card.status.rawValue)
            if let note { Text(note).foregroundStyle(theme.secondary.color).control("question-note", note) }
            if isOpen {
                if let intro = card.intro { Text(intro) }
                ForEach(Array(card.questions.enumerated()), id: \.offset) { index, question in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(card.questions.count > 1 ? "\(index + 1). \(question.text)" : question.text).foregroundStyle(theme.secondary.color)
                        if card.status == .answered { Text(answer(index)).foregroundStyle(theme.strong.color) }
                    }
                }
            }
        }
        .textSelection(.enabled)
    }

    private var note: String? {
        guard !isInChat else { return nil }
        if hasUnsent, card.answeredBy == nil || card.answeredBy?.id != viewer?.id {
            return "\(card.answeredBy.map { "\($0.name) answered first." } ?? "Another answer arrived first.") Your choices weren’t sent."
        }
        let answered = card.answers?.count { !$0.isBlank } ?? 0
        return answered < card.questions.count && card.questions.count > 1 ? "\(answered) of \(card.questions.count) answered" : nil
    }

    private var isInChat: Bool { card.status == .answeredInChat }
    private var title: String {
        if isInChat { return "Answered in chat" }
        guard let person = card.answeredBy else { return "Answered" }
        return person.id == viewer?.id ? "Answered by you" : "Answered by \(person.name)"
    }

    private func answer(_ index: Int) -> String {
        guard let answer = card.answers.flatMap({ $0.indices.contains(index) ? $0[index] : nil }), !answer.isBlank else { return "No answer" }
        let options = card.questions[index].options
        return (answer.options.compactMap { options.indices.contains($0) ? options[$0].label : nil } + [answer.other].compactMap { $0 }).joined(separator: ", ")
    }
}
