import PrismRuntime
import PrismUI
import SwiftUI

/// A task's workflow: the graph of its steps, and the code or the prompt of the selected one.
struct WorkflowView: View {
    let task: ScheduledTask
    let close: () -> Void
    private let layout: WorkflowLayout
    @State private var selected: String
    @Environment(\.theme) private var theme

    init(task: ScheduledTask, close: @escaping () -> Void) {
        self.task = task
        self.close = close
        layout = WorkflowLayout(task.workflow)
        _selected = State(initialValue: task.workflow.start)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Workflow: \(task.name)").font(.title3.weight(.semibold)).foregroundStyle(theme.strong.color)
                Text("Select a step to see its code or prompt.").foregroundStyle(theme.secondary.color)
            }
            if let check = task.check { EventCheckView(check: check) }
            HStack(alignment: .top, spacing: 18) {
                ScrollView([.vertical, .horizontal]) { WorkflowGraph(layout: layout, selected: $selected) }
                    .frame(width: min(layout.size.width, 330))
                ScrollView {
                    if let step = task.workflow.steps.first(where: { $0.id == selected }) { WorkflowStepDetail(step: step, workflow: task.workflow) }
                }
                .id(selected)
            }
            .scrollBounceBehavior(.basedOnSize, axes: [.vertical, .horizontal])
            .frame(height: min(max(layout.size.height, 300), 500))
            HStack {
                Spacer()
                PressButton("workflow-close", "Done", action: close).keyboardShortcut(.defaultAction)
            }
        }
        .padding(22)
        .frame(width: 780)
    }
}
