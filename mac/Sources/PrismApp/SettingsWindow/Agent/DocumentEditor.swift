import PrismRuntime
import PrismUI
import SwiftUI

/// Edits one document of the agent, and goes back to an earlier version of it.
struct DocumentEditor: View {
    let app: AppModel
    let field: DocumentField
    let agent: AgentDetails
    let close: () -> Void
    @State private var saved = ""
    @State private var text = ""
    @State private var reason = ""
    @State private var problem: String?
    @State private var isSaving = false
    @State private var showsHistory = false
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                PressButton("document-back", "Profile") { close() } content: { Label("Profile", systemImage: "chevron.left") }.buttonStyle(.borderless)
                Text(field.title).font(.title3.weight(.semibold))
                Spacer()
                PressButton("document-history", showsHistory ? "Edit" : "History") { showsHistory.toggle() }
            }
            if showsHistory {
                DocumentHistoryView(client: app.chat.client, field: field, current: saved, hasDraft: text != saved) { restored in
                    (saved, text) = (restored, restored)
                    showsHistory = false
                }
            } else { editor }
            if let problem { Text(problem).foregroundStyle(theme.err.color).control("document-error", problem) }
        }
        .padding(20)
        .onAppear { (saved, text) = (agent.text(of: field), agent.text(of: field)) }
        // The agent may have written the document after the pane read it.
        .task {
            guard let fresh = try? await app.chat.client.details().text(of: field), fresh != saved else { return }
            // Words that the person typed since then are based on the older text, and `save` says so.
            if text == saved { (saved, text) = (fresh, fresh) }
        }
    }

    @ViewBuilder private var editor: some View {
        Text(field.note + ".").foregroundStyle(theme.secondary.color)
        TextEditor(text: $text)
            .font(.system(size: 13, design: .monospaced))
            .scrollContentBackground(.hidden)
            .padding(10)
            .background(theme.card.color, in: .rect(cornerRadius: 10))
            .overlay { RoundedRectangle(cornerRadius: 10).stroke(theme.border.color) }
            .accessibilityLabel(field.title)
            .control("document-text", field.title, value: text, fill: { text = $0 })
        HStack {
            TextField("What changed (optional)", text: $reason).textFieldStyle(.roundedBorder)
                .control("document-reason", "What changed", value: reason, fill: { reason = $0 })
            PressButton("document-revert", "Revert") { text = saved }.disabled(text == saved)
            PressButton("document-save", "Save", action: save).keyboardShortcut("s").disabled(text == saved || isSaving)
        }
    }

    private func save() {
        guard text != saved else { return }
        isSaving = true
        let next = text
        Task {
            defer { isSaving = false }
            do {
                let current = try await app.chat.client.details().text(of: field)
                guard current == saved || current == next else {
                    saved = current
                    problem = "The document changed while you edited it. Save again to replace that text with yours, or press Revert to see it."
                    return
                }
                try await app.chat.client.saveDocument(field, next, reason: reason)
                (saved, reason, problem) = (next, "", nil)
            } catch { problem = error.localizedDescription }
        }
    }
}
