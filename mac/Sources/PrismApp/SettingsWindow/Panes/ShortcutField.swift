import AppKit
import PrismUI
import SwiftUI

/// Shows a shortcut, and takes a new one from the next key press. Delete clears it, and Escape keeps the old one.
struct ShortcutField: View {
    let id: String
    let shortcut: Shortcut?
    let change: (Shortcut?) -> Void
    @State private var monitor: Any?
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: record) {
            Text(monitor != nil ? "Type a shortcut" : shortcut?.symbols ?? "None")
                .foregroundStyle(monitor != nil || shortcut == nil ? theme.secondary.color : theme.strong.color)
                .frame(minWidth: 96)
        }
        .onDisappear(perform: stop)
        .control(id, "Shortcut", value: shortcut?.text ?? "", fill: { change(Shortcut(text: $0)) })
    }

    private func record() {
        guard monitor == nil else { return stop() }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown]) { event in
            guard let next = Shortcut(event: event) else { return nil }
            if next.text == "escape" { stop(); return nil }
            if next.text == "delete" { change(nil); stop(); return nil }
            // A key without Command, Option or Control would take a letter from every text field.
            guard !next.modifiers.isDisjoint(with: [.command, .option, .control]) else { return nil }
            change(next)
            stop()
            return nil
        }
    }

    private func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
}
