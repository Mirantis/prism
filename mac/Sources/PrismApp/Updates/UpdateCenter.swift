import Foundation
import Observation
import PrismChat
import PrismRuntime

/// One notice for two updates: the app's, and the runtime's. One press starts both.
@MainActor
@Observable
final class UpdateCenter {
    struct Notice: Equatable {
        var title: String
        var detail: String
        /// The button's title. `nil` while the update runs.
        var action: String?
        var isError = false
        /// The button shows but does nothing now.
        var isBlocked = false
    }

    let updater: AppUpdater
    private(set) var problem: String?
    private var hasAsked = false
    @ObservationIgnored private unowned let app: AppModel

    init(app: AppModel) {
        self.app = app
        updater = AppUpdater(settings: app.settings, isAllowed: app.options.allowsUpdates)
    }

    private var runtimeName: String { app.isRuntimeLocal ? "Prism" : "Prism on \(app.address.host() ?? "the other computer")" }

    var notice: Notice? {
        if app.chat.status == .unsupported {
            return Notice(title: "Update Prism", detail: "The app and \(app.isRuntimeLocal ? "the agent" : runtimeName) are too far apart in version.", action: hasAsked ? nil : "Update", isError: true)
        }
        if let problem { return Notice(title: "The update failed", detail: problem, action: "Try Again", isError: true) }
        if case .failed(let text) = updater.state { return Notice(title: "The update failed", detail: text, action: "Try Again", isError: true) }
        let runtime = app.chat.update
        if runtime?.status == .failed { return Notice(title: "\(runtimeName) could not update", detail: runtime?.errorCode ?? "It keeps the version it has.", action: "Try Again", isError: true) }
        let runtimeVersion = runtime?.status == .available ? runtime?.version : nil
        switch updater.state {
        case .ready(let version) where app.voice.isBusy: return Notice(title: "Update Prism", detail: "Version \(version) is ready. It installs after your voice chat.", action: "Restart", isBlocked: true)
        case .ready(let version): return Notice(title: "Update Prism", detail: "Version \(version) is ready. Your windows and drafts stay.", action: "Restart")
        case .available(let version): return Notice(title: "Update Prism", detail: "Version \(version) is available.", action: "Update")
        case .downloading(let version, let part): return Notice(title: "Updating Prism", detail: "Downloading version \(version), \(Int(part * 100)) %")
        default: break
        }
        if runtime?.status == .updating { return Notice(title: "Updating \(runtimeName)", detail: "It restarts when the agent is idle.") }
        return runtimeVersion.map { Notice(title: "Update \(runtimeName)", detail: "Version \($0) is available.", action: hasAsked ? nil : "Update") }
    }

    /// Connects again once the runtime runs its new version. It restarts when the agent is idle.
    private func reconnect(after old: String?) async {
        let chat = app.chat
        for _ in 0..<120 {
            try? await Task.sleep(for: .seconds(5))
            guard app.chat === chat, chat.status == .unsupported else { return }
            if let now = try? await chat.client.updateStatus().currentVersion, now != old { return await chat.reconnect() }
        }
    }

    /// Starts every update that waits. The runtime goes first, because the app's own update can end this process.
    func update() {
        problem = nil
        hasAsked = true
        Task {
            defer { hasAsked = false }
            if app.chat.status == .unsupported || [.available, .failed].contains(app.chat.update?.status) {
                do {
                    let old = try? await app.chat.client.updateStatus().currentVersion
                    try await app.chat.client.applyUpdate()
                    if app.chat.status == .unsupported { Task { await reconnect(after: old) } }
                } catch {
                    switch updater.state {
                    // The app's own update still goes on, and it can be the one that helps.
                    case .available, .ready, .downloading: break
                    case .none, .checking, .current, .failed: problem = error.localizedDescription
                    }
                }
            }
            if app.chat.status == .unsupported { updater.update() } else {
                switch updater.state {
                case .available, .ready, .failed: updater.update()
                default: break
                }
            }
        }
    }
}
