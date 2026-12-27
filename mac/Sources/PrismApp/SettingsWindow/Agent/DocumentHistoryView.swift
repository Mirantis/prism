import PrismRuntime
import PrismUI
import SwiftUI

/// The saved versions of a document. A version is compared with the current text, or with another version.
struct DocumentHistoryView: View {
    private static let live = "current"

    let client: RuntimeClient
    let field: DocumentField
    let current: String
    /// The editor holds text that is not saved, which a restore replaces.
    let hasDraft: Bool
    let restored: (String) -> Void
    @State private var history: Remote<DocumentHistory>
    @State private var texts: [String: String] = [:]
    @State private var chosen: String?
    @State private var other = live
    @State private var problem: String?
    @Environment(\.theme) private var theme

    init(client: RuntimeClient, field: DocumentField, current: String, hasDraft: Bool, restored: @escaping (String) -> Void) {
        (self.client, self.field, self.current, self.hasDraft, self.restored) = (client, field, current, hasDraft, restored)
        _history = State(initialValue: Remote { try await client.history(field) })
    }

    var body: some View {
        RemoteView(remote: history) { value in
            if value.drifted {
                HStack {
                    Label("The document has changes that are not in a saved version.", systemImage: "exclamationmark.triangle").foregroundStyle(theme.warn.color)
                    if chosen != nil { PressButton("show-drift", "Show Them") { chosen = nil }.buttonStyle(.link) }
                }
            }
            HStack(alignment: .top, spacing: 14) {
                ScrollView { LazyVStack(alignment: .leading, spacing: 2) { ForEach(value.revisions) { row($0, value) } } }.frame(width: 210)
                detail(value)
            }
            .task(id: [chosen, other, value.drifted ? value.revisions.first?.id : nil]) { await read(value) }
            .onAppear { if !value.drifted, chosen == nil, let newest = value.revisions.first { choose(newest, value) } }
        }
        if let problem { Text(problem).foregroundStyle(theme.err.color).control("history-problem", problem) }
    }

    /// The newest version is the current text, so it is compared with the one before it.
    private func choose(_ revision: DocumentRevision, _ value: DocumentHistory) {
        let isNewest = !value.drifted && revision.id == value.revisions.first?.id
        (chosen, other) = (revision.id, isNewest ? value.revisions.dropFirst().first?.id ?? Self.live : Self.live)
    }

    private func row(_ revision: DocumentRevision, _ value: DocumentHistory) -> some View {
        PressButton("revision:" + revision.id, revision.title) { choose(revision, value) } content: {
            VStack(alignment: .leading, spacing: 2) {
                Text(revision.title).fontWeight(.medium).lineLimit(1)
                Text((revision.actor == "user" ? "You" : "Agent") + " · " + when(revision)).font(.caption).foregroundStyle(theme.secondary.color)
            }
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(chosen == revision.id ? theme.selected.color : .clear, in: .rect(cornerRadius: 8))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder private func detail(_ value: DocumentHistory) -> some View {
        if let chosen, let revision = value.revisions.first(where: { $0.id == chosen }), let content = texts[chosen] {
            let compared = other == Self.live ? current : texts[other]
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    NamedPicker(id: "compare-with", title: "Compare with", selection: $other,
                                choices: [(Self.live, "Current text")] + value.revisions.filter { $0.id != chosen }.map { ($0.id, "\($0.title), \(when($0))") })
                    Spacer()
                    restoreButton(revision, content, newest: value.revisions.first?.id)
                }
                if content == current { Text("This version is the current text.").foregroundStyle(theme.secondary.color) }
                if let compared, content != compared { diff(old: compared, new: content) }
            }
        } else if chosen == nil, value.drifted, let newest = value.revisions.first, let content = texts[newest.id] {
            VStack(alignment: .leading, spacing: 10) {
                Text("From the newest saved version to the current text").foregroundStyle(theme.secondary.color)
                diff(old: content, new: current)
            }
        } else {
            Text(value.revisions.isEmpty ? "No saved versions yet." : "").foregroundStyle(theme.secondary.color).frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder private func restoreButton(_ revision: DocumentRevision, _ content: String, newest: String?) -> some View {
        if hasDraft {
            ConfirmButton(id: "restore-version", title: "Restore", question: "Replace the text you have not saved?") { restore(revision, content, newest: newest) }
        } else {
            PressButton("restore-version", "Restore") { restore(revision, content, newest: newest) }.disabled(content == current)
        }
    }

    private func diff(old: String, new: String) -> some View {
        ScrollView { DiffView(old: old, new: new).frame(maxWidth: .infinity, alignment: .leading) }.background(theme.card.color, in: .rect(cornerRadius: 10))
    }

    private func when(_ revision: DocumentRevision) -> String { revision.createdAt.formatted(date: .abbreviated, time: .shortened) }

    /// A saved version never changes, so its text is read once.
    private func read(_ value: DocumentHistory) async {
        for id in [chosen ?? (value.drifted ? value.revisions.first?.id : nil), other == Self.live ? nil : other].compactMap({ $0 }) where texts[id] == nil {
            do {
                texts[id] = try await client.revision(field, id).content
                problem = nil
            } catch { if !Task.isCancelled { problem = error.localizedDescription } }
        }
    }

    private func restore(_ revision: DocumentRevision, _ content: String, newest: String?) {
        guard let newest else { return }
        Task {
            do {
                try await client.restore(field, revision.id, expected: newest)
                restored(content)
            } catch let error as RuntimeError where error.isConflict {
                problem = "The document changed. The list is new now, so look again."
                await history.load()
            } catch { problem = error.localizedDescription }
        }
    }
}

extension DocumentRevision {
    var title: String {
        if !reason.isEmpty { return reason }
        return switch method {
        case "seed": "First version"
        case "rollback": "Restored version"
        case "clear": "Cleared"
        case "edit": "Edited"
        default: "Saved"
        }
    }
}
