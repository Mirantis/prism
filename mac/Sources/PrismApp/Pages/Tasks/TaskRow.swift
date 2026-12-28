import PrismRuntime
import PrismUI
import SwiftUI

struct TaskRow: View {
    let app: AppModel
    let window: WindowModel
    let task: ScheduledTask
    let remote: Remote<[ScheduledTask]>
    let channels: [ChannelMapping]
    @Environment(\.theme) private var theme

    var body: some View {
        PageRow {
            Toggle("", isOn: Binding { task.isActive } set: { on in remote.change { _ = try await app.chat.client.updateTask(task.id, ["isActive": .bool(on)]) } })
                .toggleStyle(.switch).labelsHidden().controlSize(.small)
                .control("task-active:" + task.name, task.name, value: task.isActive ? "on" : "off",
                         press: { remote.change { _ = try await app.chat.client.updateTask(task.id, ["isActive": .bool(!task.isActive)]) } })
            VStack(alignment: .leading, spacing: 3) {
                Text(task.name).fontWeight(.medium).foregroundStyle(theme.strong.color)
                Text(when).font(.callout).foregroundStyle(theme.secondary.color)
                if let text = task.instruction, !text.isEmpty { Text(text).font(.callout).lineLimit(1).foregroundStyle(theme.secondary.color) }
                if let check = task.check { Text(check.summary).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle).foregroundStyle(theme.secondary.color) }
                if let delivery { Text(delivery).font(.callout).foregroundStyle(theme.secondary.color).control("task-delivery:" + task.name, delivery) }
                if task.failedChecks > 0 { Label("\(task.failedChecks) failed checks", systemImage: "exclamationmark.triangle").font(.callout).foregroundStyle(theme.warn.color) }
            }
            Spacer()
            if task.hasWorkflow { RowButton(id: "workflow:" + task.name, title: "View Workflow", symbol: "point.topleft.down.to.point.bottomright.curvepath") { window.panel = .workflow(task) } }
            RowButton(id: "edit-task:" + task.name, title: "Edit", symbol: "pencil") { window.panel = .task(task) }
            ConfirmButton(id: "delete-task:" + task.name, title: "Delete", question: "Delete this task?", symbol: "trash") { remote.change { try await app.chat.client.deleteTask(task.id) } }
        }
        .control("task:" + task.name, task.name, value: when)
    }

    /// Everywhere is the usual place, so only another one shows.
    private var delivery: String? { task.threadId != nil || task.deliverTo == .all ? nil : task.deliverTo.sentence(task.channelIds, channels) }

    private var when: String {
        let schedule = task.isEvent ? "When something new appears" : task.recurring ? CronText.describe(task.schedule) : "Once"
        let next = task.isActive ? task.nextRunAt.map { (task.isEvent ? "next check " : "next ") + $0.formatted(.relative(presentation: .named)) } : "off"
        let last = task.lastRunAt.map { "last run " + $0.formatted(.relative(presentation: .named)) } ?? "not run yet"
        return [schedule, next, last].compactMap { $0 }.joined(separator: " · ")
    }
}
