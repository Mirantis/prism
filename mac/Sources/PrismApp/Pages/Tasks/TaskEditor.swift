import PrismRuntime
import PrismUI
import SwiftUI

/// Makes a scheduled task, or edits one.
struct TaskEditor: View {
    let app: AppModel
    let task: ScheduledTask?
    let close: (_ saved: Bool) -> Void
    @State private var input = ScheduledTaskInput()
    @State private var interval = ""
    @State private var problems: [String: String] = [:]
    @State private var problem: String?
    @State private var isSaving = false
    @State private var zone: String?
    @Environment(\.theme) private var theme

    init(app: AppModel, task: ScheduledTask?, close: @escaping (_ saved: Bool) -> Void) {
        (self.app, self.task, self.close) = (app, task, close)
        guard let task else { return }
        _input = State(initialValue: ScheduledTaskInput(name: task.name, schedule: task.schedule, instruction: task.instruction ?? "", deliverTo: task.deliverTo, channelIds: task.channelIds))
        _interval = State(initialValue: task.checkIntervalMinutes.map(String.init) ?? "")
    }

    private static let presets = ["0 9 * * *", "0 9 * * 1-5", "0 9 * * 1", "0 * * * *", "*/15 * * * *"]

    var body: some View {
        EditorSheet(title: task.map { "Edit “\($0.name)”" } ?? "New Task", save: task == nil ? "Schedule" : "Save", canSave: canSave, isSaving: isSaving, problem: problem, close: { close(false) }, action: save) {
            field("Name", $input.name, key: "name", prompt: "Morning summary")
            if let task, task.isEvent { event(task) } else { schedule }
            TextArea(id: "task-instruction", title: "What to do", text: $input.instruction,
                     note: task?.hasWorkflow == true ? "This task runs its own steps. The text only describes it." : nil, problem: problems["instruction"], height: 110)
            if task?.threadId != nil {
                Text("The task answers in the conversation that made it.").foregroundStyle(theme.secondary.color)
            } else {
                DeliveryField(app: app, id: "task-delivery", to: $input.deliverTo, channels: $input.channelIds, problem: problems["deliverTo"] ?? problems["channelIds"])
            }
        }
        .task { zone = try? await app.chat.client.details().timezone }
    }

    /// The time of a task that runs once, while its schedule is as it was.
    private var once: Date? { task?.recurring == false && input.schedule == task?.schedule ? task?.nextRunAt : nil }

    @ViewBuilder private var schedule: some View {
        let choices = Set(Self.presets + [input.schedule]).sorted { index($0) < index($1) }
        NamedPicker(id: "task-preset", title: "When", selection: $input.schedule, choices: choices.map { ($0, $0 == input.schedule && once != nil ? "Once" : CronText.describe($0)) })
        field("Schedule (cron)", $input.schedule, key: "schedule", prompt: "0 9 * * *",
              note: once.map { "Runs once, \($0.formatted(date: .abbreviated, time: .shortened)). Choose a schedule to repeat it." } ?? zone.map { "In the agent’s time zone, \($0)." })
    }

    @ViewBuilder private func event(_ task: ScheduledTask) -> some View {
        if let check = task.check {
            VStack(alignment: .leading, spacing: 8) {
                Text("Runs when this check finds something new")
                EventCheckView(check: check)
            }
        }
        field("Check every (minutes)", $interval, key: "checkIntervalMinutes", prompt: "Automatic", note: "Automatic checks 5 minutes after something new, then less often while nothing is new, up to once an hour.")
    }

    private func index(_ schedule: String) -> Int { Self.presets.firstIndex(of: schedule) ?? 99 }

    private func field(_ title: String, _ text: Binding<String>, key: String, prompt: String, note: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            TextField(title, text: text, prompt: Text(prompt)).control("task-" + key, title, value: text.wrappedValue, fill: { text.wrappedValue = $0 })
            if let problem = problems[key] {
                Text(problem).font(.callout).foregroundStyle(theme.err.color).control("problem:" + key, problem)
            } else if let note { Text(note).font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true).control("note:" + key, note) }
        }
    }

    /// A task that waits for something new has no schedule.
    private var canSave: Bool {
        func has(_ text: String) -> Bool { text.contains { !$0.isWhitespace } }
        return has(input.name) && (task?.isEvent == true || has(input.schedule)) && has(input.instruction)
    }

    private func save() {
        (problems, problem) = ([:], nil)
        guard interval.trimmed.isEmpty || Int(interval.trimmed) != nil else { return problems["checkIntervalMinutes"] = "Enter a whole number of minutes, or nothing." }
        if input.deliverTo != .slack { input.channelIds = [] }
        // The runtime refuses a change that changes nothing.
        if let task, changes(task) == .object([:]) { return close(false) }
        isSaving = true
        Task {
            do {
                if let task { _ = try await app.chat.client.updateTask(task.id, changes(task)) } else { _ = try await app.chat.client.createTask(input) }
                close(true)
            } catch let error as RuntimeError where !error.fieldErrors.isEmpty {
                problems = error.fieldErrors
            } catch { problem = error.localizedDescription }
            isSaving = false
        }
    }

    /// Only what changed: a schedule that is sent is read again from now.
    private func changes(_ task: ScheduledTask) -> JSONValue {
        var changes: [String: JSONValue] = [:]
        if input.name != task.name { changes["name"] = .string(input.name) }
        if !task.isEvent, input.schedule != task.schedule { changes["schedule"] = .string(input.schedule) }
        if input.instruction != task.instruction ?? "" { changes["instruction"] = .string(input.instruction) }
        if input.deliverTo != task.deliverTo { changes["deliverTo"] = .string(input.deliverTo.rawValue) }
        if input.channelIds != task.channelIds { changes["channelIds"] = input.channelIds.json }
        if task.isEvent, Int(interval.trimmed) != task.checkIntervalMinutes { changes["checkIntervalMinutes"] = Int(interval.trimmed).map { .number(Double($0)) } ?? .null }
        return .object(changes)
    }
}
