import PrismRuntime
import PrismUI
import SwiftUI

/// The uncommitted changes in a conversation's folder, as `/diff` shows them.
struct ChangesView: View {
    let changes: WorkspaceChanges
    let close: () -> Void
    @State private var lines: [[WorkspaceChanges.Line]] = []
    @State private var closed: Set<String> = []
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Uncommitted changes").font(.headline).foregroundStyle(theme.strong.color)
                Text((changes.workspaceRoot as NSString).abbreviatingWithTildeInPath).foregroundStyle(theme.secondary.color).textSelection(.enabled).lineLimit(1).truncationMode(.middle)
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(changes.files.enumerated()), id: \.element.id) { index, file in
                        header(file)
                        if !closed.contains(file.id), index < lines.count { ForEach(lines[index], content: row).padding(.horizontal, 1) }
                    }
                    if changes.truncated { Text("There is more than this. Use git in the folder to see all of it.").foregroundStyle(theme.secondary.color).padding(12) }
                }
            }
            .background(theme.card.color, in: .rect(cornerRadius: 10))
            .overlay { RoundedRectangle(cornerRadius: 10).stroke(theme.border.color) }
            .clipShape(.rect(cornerRadius: 10))
            HStack {
                Spacer()
                PressButton("changes-done", "Done", action: close).keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 760, height: 560)
        .task { lines = await Task.detached { [changes] in changes.lines() }.value }
    }

    private func header(_ file: WorkspaceChanges.File) -> some View {
        PressButton("change:" + file.path, "\(file.path), \(file.untracked ? "new file, " : "")\(file.additions) added, \(file.deletions) removed") {
            closed.formSymmetricDifference([file.id])
        } content: {
            HStack(spacing: 8) {
                Image(systemName: "chevron.right").imageScale(.small).rotationEffect(.degrees(closed.contains(file.id) ? 0 : 90)).foregroundStyle(theme.secondary.color)
                Text(file.path).fontWeight(.medium).foregroundStyle(theme.strong.color).lineLimit(1).truncationMode(.middle)
                if file.untracked { Text("New").font(.caption).foregroundStyle(theme.secondary.color) }
                Spacer(minLength: 12)
                if file.additions > 0 { Text("+\(file.additions)").foregroundStyle(theme.ok.color) }
                if file.deletions > 0 { Text("−\(file.deletions)").foregroundStyle(theme.err.color) }
            }
            .monospacedDigit()
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .background(theme.selected.color.opacity(0.5), in: Rectangle())
    }

    private func row(_ line: WorkspaceChanges.Line) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(line.kind == .added ? "+" : line.kind == .removed ? "−" : " ")
            Text(line.text.isEmpty ? " " : line.text).textSelection(.enabled)
        }
        .font(.system(size: 12, design: .monospaced))
        .foregroundStyle(color(line.kind))
        .padding(.horizontal, 12)
        .padding(.vertical, line.kind == .place ? 5 : 1)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background([.added, .removed].contains(line.kind) ? color(line.kind).opacity(0.1) : .clear, in: Rectangle())
        .accessibilityElement()
        .accessibilityLabel((line.kind == .added ? "Added: " : line.kind == .removed ? "Removed: " : "") + line.text)
    }

    private func color(_ kind: WorkspaceChanges.Line.Kind) -> Color {
        switch kind {
        case .added: theme.ok.color
        case .removed: theme.err.color
        case .same: theme.body.color
        case .place: theme.secondary.color
        }
    }
}
