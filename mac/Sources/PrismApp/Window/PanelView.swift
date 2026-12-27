import SwiftUI

/// What a sheet of the window shows.
struct PanelView: View {
    let app: AppModel
    let window: WindowModel
    let panel: WindowModel.Panel

    var body: some View {
        switch panel {
        case .palette: PaletteView(app: app, window: window)
        case .feedback: FeedbackView(app: app, window: window)
        case .context(let breakdown): ContextBreakdownView(breakdown: breakdown) { window.panel = nil }
        case .changes(let changes): ChangesView(changes: changes) { window.panel = nil }
        case .signIn(let agent): SignInSheet(app: app, agent: agent) { window.panel = nil }
        case .task(let task): TaskEditor(app: app, task: task) { window.closeEditor(saved: $0) }
        case .webhook(let hook): WebhookEditor(app: app, hook: hook) { window.closeEditor(saved: $0) }
        case .workflow(let task): WorkflowView(task: task) { window.panel = nil }
        case .spending(let thread): SpendingThreadView(app: app, thread: thread) { window.panel = nil }
        }
    }
}
