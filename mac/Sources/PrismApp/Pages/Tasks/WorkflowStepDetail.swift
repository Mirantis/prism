import PrismRuntime
import PrismUI
import SwiftUI

/// One step of a workflow: its kind, where a run goes after it, and its code or its prompt and the form of its answer.
struct WorkflowStepDetail: View {
    let step: Workflow.Step
    let workflow: Workflow
    @Environment(\.theme) private var theme

    private var summary: String {
        let names = step.next.map { id in workflow.steps.first { $0.id == id }?.name ?? id }.joined(separator: " or ")
        let next = names.isEmpty ? "Ends the run" : step.kind == "code" ? "Goes to \(names), or ends the run" : "Goes to \(names)"
        return "\(step.kindTitle) step · \(next)"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(step.name).font(.headline).foregroundStyle(theme.strong.color)
                Text(summary).font(.callout).foregroundStyle(theme.secondary.color)
            }
            .fixedSize(horizontal: false, vertical: true)
            .control("step-detail", step.name, value: summary)
            if let code = step.code { CodeText(code: code, language: "javascript") }
            if let prompt = step.prompt {
                part("Prompt") {
                    Text(prompt).foregroundStyle(theme.body.color).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        .padding(12).frame(maxWidth: .infinity, alignment: .leading).background(theme.band.color, in: .rect(cornerRadius: 10))
                }
            }
            if let schema = step.outputSchema, schema != .null { part("Form of its answer") { CodeText(code: schema.pretty, language: "json") } }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func part(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.callout.weight(.medium)).foregroundStyle(theme.secondary.color)
            content()
        }
    }
}
