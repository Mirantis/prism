import AppKit
import Observation
import Sparkle

/// The app's own updates. Sparkle checks the signed feed of the releases and downloads; the app shows one notice.
@MainActor
@Observable
final class AppUpdater: NSObject {
    enum State: Equatable {
        case none, checking, current
        case available(String), downloading(String, Double), ready(String)
        case failed(String)
    }

    private(set) var state = State.none
    @ObservationIgnored private var updater: SPUUpdater?
    @ObservationIgnored private let settings: SettingsStore
    @ObservationIgnored private var answer: ((SPUUserUpdateChoice) -> Void)?
    @ObservationIgnored private var installNow: (() -> Void)?
    /// True when the person already agreed to the update that the next check finds.
    @ObservationIgnored private var installsWhenFound = false
    @ObservationIgnored private var expected: UInt64 = 0
    @ObservationIgnored private var received: UInt64 = 0
    @ObservationIgnored private var tracker: Tracker?

    init(settings: SettingsStore, isAllowed: Bool) {
        self.settings = settings
        super.init()
        let info = Bundle.main.infoDictionary
        let isSetUp = ["SUFeedURL", "SUPublicEDKey"].allSatisfy { (info?[$0] as? String)?.isEmpty == false }
        guard isSetUp, isAllowed else { return }
        let updater = SPUUpdater(hostBundle: .main, applicationBundle: .main, userDriver: self, delegate: self)
        self.updater = updater
        do { try updater.start() } catch {
            state = .failed(error.localizedDescription)
            return
        }
        tracker = Tracker { [settings] in
            updater.automaticallyChecksForUpdates = settings[Settings.checkForUpdates]
            updater.automaticallyDownloadsUpdates = settings[Settings.checkForUpdates] && settings[Settings.downloadUpdates]
        }
    }

    var canCheck: Bool { updater != nil }

    func check() {
        // An update that waits for an answer already shows.
        guard let updater, answer == nil, installNow == nil, state != .checking else { return }
        state = .checking
        Task {
            // Sparkle needs a moment to end the check before this one.
            for _ in 0..<100 where !updater.canCheckForUpdates { try? await Task.sleep(for: .milliseconds(50)) }
            guard updater.canCheckForUpdates else { return state = .none }
            updater.checkForUpdates()
        }
    }

    /// Goes on with the update: finds and downloads it, or restarts the app when it is ready.
    func update() {
        if let installNow { return installNow() }
        if let answer {
            self.answer = nil
            return answer(.install)
        }
        installsWhenFound = true
        check()
    }

    private var version: String {
        switch state {
        case .available(let version), .downloading(let version, _), .ready(let version): version
        default: ""
        }
    }
}

extension AppUpdater: SPUUpdaterDelegate {
    /// The update is on this Mac. It installs when the app quits, or when the person restarts it.
    nonisolated func updater(_ updater: SPUUpdater, willInstallUpdateOnQuit item: SUAppcastItem, immediateInstallationBlock block: @escaping () -> Void) -> Bool {
        let version = item.displayVersionString
        nonisolated(unsafe) let block = block
        MainActor.assumeIsolated {
            installNow = block
            state = .ready(version)
        }
        return true
    }
}

extension AppUpdater: SPUUserDriver {
    func show(_ request: SPUUpdatePermissionRequest) async -> SUUpdatePermissionResponse {
        SUUpdatePermissionResponse(automaticUpdateChecks: settings[Settings.checkForUpdates], sendSystemProfile: false)
    }
    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) { state = .checking }
    func showUpdateFound(with item: SUAppcastItem, state update: SPUUserUpdateState, reply: @escaping (SPUUserUpdateChoice) -> Void) {
        if installsWhenFound, update.stage == .notDownloaded {
            installsWhenFound = false
            state = .downloading(item.displayVersionString, 0)
            return reply(.install)
        }
        answer = reply
        state = update.stage == .notDownloaded ? .available(item.displayVersionString) : .ready(item.displayVersionString)
    }
    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) {}
    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) {}
    func showUpdateNotFoundWithError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        installsWhenFound = false
        state = .current
        acknowledgement()
    }
    /// Only for a check or an update that the person started. A background check that fails runs again later.
    func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        installsWhenFound = false
        state = .failed(error.localizedDescription)
        acknowledgement()
    }
    func showDownloadInitiated(cancellation: @escaping () -> Void) {
        (expected, received) = (0, 0)
        state = .downloading(version, 0)
    }
    func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) { expected = expectedContentLength }
    func showDownloadDidReceiveData(ofLength length: UInt64) {
        received += length
        state = .downloading(version, expected > 0 ? min(1, Double(received) / Double(expected)) : 0)
    }
    func showDownloadDidStartExtractingUpdate() { state = .downloading(version, 1) }
    func showExtractionReceivedProgress(_ progress: Double) {}
    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        answer = reply
        state = .ready(version)
    }
    func showInstallingUpdate(withApplicationTerminated applicationTerminated: Bool, retryTerminatingApplication: @escaping () -> Void) {}
    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) { acknowledgement() }
    func dismissUpdateInstallation() { answer = nil }
    func showUpdateInFocus() {}
}
