import PrismRuntime
import PrismUI
import SwiftUI

struct WebhookRunList: View {
    let app: AppModel
    @State private var open: Set<String> = []
    @Environment(\.theme) private var theme

    var body: some View {
        PagedList(empty: "No webhook runs yet.", isGoing: { $0.isGoing }) { try await app.chat.client.webhookRuns(cursor: $0) } row: { run in
            PageRow {
                VStack(alignment: .leading, spacing: 8) {
                    PressButton("webhook-run:" + run.id, run.name, value: run.words) { open.formSymmetricDifference([run.id]) } content: {
                        HStack(spacing: 10) {
                            Circle().fill(color(run.status)).frame(width: 8, height: 8)
                            Text(run.name).fontWeight(.medium).foregroundStyle(theme.strong.color)
                            if run.event != "unknown" { Text(run.event).lineLimit(1).foregroundStyle(theme.secondary.color) }
                            if run.coalescedInto != nil { Label("With an earlier event", systemImage: "square.stack").font(.caption).foregroundStyle(theme.secondary.color) }
                            Spacer()
                            Text(run.words).foregroundStyle(theme.secondary.color)
                            Text(run.createdAt.formatted(.relative(presentation: .named))).foregroundStyle(theme.secondary.color)
                        }
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    if open.contains(run.id) { WebhookRunDetails(app: app, run: run).id(run.status) }
                }
            }
        }
    }

    private func color(_ status: String) -> Color {
        switch status {
        case "failed": theme.err.color
        case "budget_exceeded": theme.warn.color
        case "running": theme.accent.color
        case "completed", "delivered": theme.ok.color
        default: theme.faint.color
        }
    }
}

extension WebhookRun {
    var isGoing: Bool { status == "queued" || status == "running" }
    var words: String {
        switch status {
        case "suppressed": "Nothing to report"
        case "budget_exceeded": "Spending limit reached"
        default: status.replacing("_", with: " ").capitalized
        }
    }
}
