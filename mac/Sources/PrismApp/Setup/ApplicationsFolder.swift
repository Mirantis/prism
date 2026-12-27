import AppKit

/// Offers to move an app that was opened from the disk image or from Downloads, because updates need a fixed place.
@MainActor
enum ApplicationsFolder {
    static func offerMove(settings: SettingsStore) {
        let app = Bundle.main.bundleURL
        guard app.pathExtension == "app", !isIn(app), !settings[Settings.staysOutOfApplications] else { return }
        let target = folder.appending(path: app.lastPathComponent)
        let alert = NSAlert()
        alert.messageText = "Move Prism to the Applications folder?"
        alert.informativeText = "Prism can update itself only from there."
        alert.addButton(withTitle: "Move to Applications")
        alert.addButton(withTitle: "Not Now")
        alert.showsSuppressionButton = true
        let answer = alert.runModal()
        if alert.suppressionButton?.state == .on { settings[Settings.staysOutOfApplications] = true }
        guard answer == .alertFirstButtonReturn else { return }
        do {
            try move(app, to: target)
            let options = NSWorkspace.OpenConfiguration()
            options.createsNewApplicationInstance = true
            NSWorkspace.shared.openApplication(at: target, configuration: options) { _, _ in Task { @MainActor in NSApp.terminate(nil) } }
        } catch { NSAlert(error: error).runModal() }
    }

    static func isIn(_ app: URL) -> Bool {
        let path = app.resolvingSymlinksInPath().path(percentEncoded: false)
        return path.hasPrefix("/Applications/") || path.hasPrefix(URL.homeDirectory.appending(path: "Applications").path(percentEncoded: false) + "/")
    }

    /// `/Applications`, or the person's own folder when they may not write there.
    static var folder: URL {
        FileManager.default.isWritableFile(atPath: "/Applications") ? URL(filePath: "/Applications") : URL.homeDirectory.appending(path: "Applications")
    }

    static func move(_ app: URL, to target: URL) throws {
        let files = FileManager.default
        try files.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
        // The new copy is complete before an old one leaves.
        let copy = target.deletingLastPathComponent().appending(path: ".Prism-\(UUID().uuidString).app")
        try files.copyItem(at: app, to: copy)
        // macOS runs a downloaded app from a hidden place until this mark is gone. The person opened the app already.
        for case let file as URL in files.enumerator(at: copy, includingPropertiesForKeys: nil) ?? .init() { removexattr(file.path(percentEncoded: false), "com.apple.quarantine", XATTR_NOFOLLOW) }
        removexattr(copy.path(percentEncoded: false), "com.apple.quarantine", 0)
        if files.fileExists(atPath: target.path(percentEncoded: false)) { try files.trashItem(at: target, resultingItemURL: nil) }
        try files.moveItem(at: copy, to: target)
        if app.path(percentEncoded: false).hasPrefix(URL.homeDirectory.path(percentEncoded: false)) { try? files.trashItem(at: app, resultingItemURL: nil) }
    }
}
