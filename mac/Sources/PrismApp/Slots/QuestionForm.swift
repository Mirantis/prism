import PrismGeneratedUI
import PrismRuntime
import PrismUI
import SwiftUI

/// A waiting card. A number key chooses an option, and a single choice moves to the next question.
struct QuestionForm: View {
    let card: QuestionCard
    @Binding var hasUnsent: Bool
    let send: ([QuestionCard.Answer]) async throws -> Void
    @State private var step = 0
    @State private var choices: [QuestionChoice]
    @State private var isSending = false
    @State private var error: String?
    @FocusState private var isFocused: Bool
    @Environment(\.theme) private var theme

    init(card: QuestionCard, hasUnsent: Binding<Bool>, send: @escaping ([QuestionCard.Answer]) async throws -> Void) {
        self.card = card
        _hasUnsent = hasUnsent
        self.send = send
        _choices = State(initialValue: Array(repeating: QuestionChoice(), count: card.questions.count))
    }

    private var question: QuestionCard.Question { card.questions[step] }
    private var isLast: Bool { step == card.questions.count - 1 }
    private var isSeveral: Bool { card.questions.count > 1 }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if isSeveral { steps }
            if let intro = card.intro { Text(intro).fixedSize(horizontal: false, vertical: true) }
            VStack(alignment: .leading, spacing: 3) {
                Text(question.text).font(.system(size: 15, weight: .semibold)).foregroundStyle(theme.strong.color).fixedSize(horizontal: false, vertical: true)
                if question.multiSelect { Text("Choose any").font(.callout).foregroundStyle(theme.secondary.color) }
            }
            .control("question", question.text, value: isSeveral ? "\(step + 1)/\(card.questions.count)" : nil)
            VStack(spacing: 2) {
                ForEach(Array(question.options.enumerated()), id: \.offset) { index, option in
                    QuestionOption(number: index + 1, option: option, isRecommended: question.recommended == option.label, isMultiple: question.multiSelect,
                                   isChosen: choices[step].options.contains(index)) { choose(index) }
                }
            }
            .padding(.horizontal, -8)
            if question.allowOther { otherField }
            if let error { Text(error).foregroundStyle(theme.err.color).control("question-error", error) }
            buttons
        }
        .disabled(isSending)
        .onChange(of: choices) { hasUnsent = choices.contains(where: \.isAnswered) }
        .focusable()
        .focusEffectDisabled()
        .focused($isFocused)
        .onKeyPress(characters: .decimalDigits, phases: .down) { press in
            guard let number = Int(press.characters), question.options.indices.contains(number - 1) else { return .ignored }
            choose(number - 1)
            return .handled
        }
    }

    private var steps: some View {
        HStack(spacing: 4) {
            ForEach(card.questions.indices, id: \.self) { index in
                PressButton("question-step:\(index + 1)", "Question \(index + 1)\(choices[index].isAnswered ? ", answered" : "")") { step = index } content: {
                    Capsule().fill(index == step ? theme.accent.color : choices[index].isAnswered ? theme.accent.color.opacity(0.5) : theme.selected.color)
                        .frame(height: index == step ? 5 : 3).frame(height: 14).contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
            Text("\(step + 1) of \(card.questions.count)").font(.callout).monospacedDigit().foregroundStyle(theme.secondary.color).padding(.leading, 6)
        }
    }

    private var otherField: some View {
        let text = Binding { choices[step].other } set: { choices[step].type(String($0.prefix(card.otherMaxLength)), multiSelect: question.multiSelect) }
        return TextField("Something else", text: text, axis: .vertical)
            .textFieldStyle(.plain)
            .lineLimit(1...5)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(theme.background.color, in: .rect(cornerRadius: 8))
            .overlay { RoundedRectangle(cornerRadius: 8).stroke(theme.border.color) }
            .onSubmit { if choices[step].isAnswered { isLast ? submit() : advance() } }
            .control("question-other", "Something else", value: choices[step].other, fill: { text.wrappedValue = $0 })
    }

    private var buttons: some View {
        HStack(spacing: 8) {
            if step > 0 { PressButton("question-back", "Back") { step -= 1 }.buttonStyle(.borderless) }
            Spacer()
            if isSeveral, isLast { Text("\(choices.count(where: \.isAnswered)) of \(choices.count) answered").font(.callout).foregroundStyle(theme.secondary.color) }
            if isLast {
                PressButton("question-send", isSending ? "Sending…" : isSeveral ? "Send Answers" : "Send Answer", action: submit)
                    .buttonStyle(UIButtonStyle(kind: .primary)).disabled(!choices.contains(where: \.isAnswered))
            } else {
                if !choices[step].isAnswered { PressButton("question-skip", "Skip", action: advance).buttonStyle(.borderless) }
                PressButton("question-next", "Next", action: advance).buttonStyle(UIButtonStyle(kind: .primary)).disabled(!choices[step].isAnswered)
            }
        }
    }

    private func choose(_ option: Int) {
        choices[step].toggle(option, multiSelect: question.multiSelect)
        if !question.multiSelect { advance() }
    }

    private func advance() { if !isLast { step += 1 } }

    private func submit() {
        guard !isSending, choices.contains(where: \.isAnswered) else { return }
        isSending = true
        error = nil
        hasUnsent = false
        Task {
            do { try await send(choices.map(\.answer)) } catch {
                self.error = error.localizedDescription
                hasUnsent = true
            }
            isSending = false
        }
    }
}
