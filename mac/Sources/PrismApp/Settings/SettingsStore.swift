import Foundation
import Observation
import PrismRuntime

/// `~/.prism/settings.json`, which the app shares with the terminal UI. It writes only `httpUrl` and its own
/// `mac` key, and picks up an edit by hand at once.
@MainActor
@Observable
final class SettingsStore {
    private(set) var shared: [String: JSONValue] = [:]
    private(set) var own: [String: JSONValue] = [:]
    /// Why the file is not used.
    private(set) var problem: String?
    @ObservationIgnored let file: URL
    @ObservationIgnored private let canWrite: Bool
    @ObservationIgnored private var watcher: FileWatcher?

    init(file: URL, canWrite: Bool = true) {
        self.file = file
        self.canWrite = canWrite
        read()
        watcher = FileWatcher(file: file) { [weak self] in self?.read() }
    }

    subscript<Value>(setting: Setting<Value>) -> Value {
        get { (setting.isShared ? shared : own)[setting.key].flatMap(Value.init(json:)) ?? setting.standard }
        set {
            let value: JSONValue? = newValue == setting.standard ? .none : .some(newValue.json)
            if setting.isShared { shared[setting.key] = value } else { own[setting.key] = value }
            if setting.isShared { write(setting.key, value) } else { write("mac", own.isEmpty ? .none : .some(.object(own))) }
        }
    }

    private func read() {
        guard let data = try? Data(contentsOf: file) else {
            (shared, own, problem) = ([:], [:], nil)
            return
        }
        guard let object = (try? JSONDecoder().decode(JSONValue.self, from: data))?.object else {
            problem = "\(file.lastPathComponent) is not a JSON object, so the app uses its defaults."
            return
        }
        problem = nil
        if shared != object { shared = object }
        let mac = object["mac"]?.object ?? [:]
        if own != mac { own = mac }
    }

    /// Puts one key into the newest text of the file, so another program's change is kept.
    private func write(_ key: String, _ value: JSONValue?) {
        guard canWrite else { return }
        let target = file.resolvingSymlinksInPath()
        var text = SettingsText.empty
        if FileManager.default.fileExists(atPath: target.path(percentEncoded: false)) {
            guard let current = try? String(contentsOf: target, encoding: .utf8) else {
                problem = "\(file.lastPathComponent) can’t be read as UTF-8 text, so the app does not save its settings."
                return
            }
            guard let object = SettingsText(current) else { return }
            text = object
        }
        text.set(key, to: value)
        let mode = (try? FileManager.default.attributesOfItem(atPath: target.path))?[.posixPermissions]
        try? FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
        guard (try? Data(text.text.utf8).write(to: target, options: .atomic)) != nil else { return }
        if let mode { try? FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: target.path) }
    }
}
