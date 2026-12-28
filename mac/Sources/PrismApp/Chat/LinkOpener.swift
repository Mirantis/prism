import AppKit

/// Opens a link from a conversation. A web page or an email opens at once. A link that starts another app asks first,
/// because the agent wrote it.
@MainActor
enum LinkOpener {
    private static let usual: Set<String> = ["http", "https", "mailto"]
    /// A script or a file never opens from a conversation, whatever the settings say.
    static let refused: Set<String> = ["javascript", "data", "file", "vbscript"]

    enum Decision: Equatable { case open, ask(String), refuse }

    static func decide(_ url: URL, policy: LinkPolicy, trusted: [String]) -> Decision {
        guard let scheme = url.scheme?.lowercased() else { return .refuse }
        if refused.contains(scheme) { return .refuse }
        if usual.contains(scheme) || trusted.contains(scheme) { return .open }
        switch policy {
        case .always: return .open
        case .never: return .refuse
        case .ask: return .ask(scheme)
        }
    }

    /// Set by tests and background runs, which open nothing.
    static var opened: ((URL) -> Void)?

    static func open(_ url: URL, settings: SettingsStore, window: NSWindow?) {
        switch decide(url, policy: settings[Settings.appLinks], trusted: settings[Settings.trustedLinks]) {
        case .open: launch(url)
        case .refuse: NSSound.beep()
        case .ask(let scheme):
            guard let window, opened == nil else { return }
            let alert = NSAlert()
            alert.messageText = "Open this link in another app?"
            alert.informativeText = url.absoluteString
            alert.addButton(withTitle: "Open")
            alert.addButton(withTitle: "Cancel")
            alert.showsSuppressionButton = true
            alert.suppressionButton?.title = "Always open \(scheme) links"
            alert.beginSheetModal(for: window) { response in
                guard response == .alertFirstButtonReturn else { return }
                if alert.suppressionButton?.state == .on { settings[Settings.trustedLinks] += [scheme] }
                launch(url)
            }
        }
    }

    private static func launch(_ url: URL) { if let opened { opened(url) } else { NSWorkspace.shared.open(url) } }
}
