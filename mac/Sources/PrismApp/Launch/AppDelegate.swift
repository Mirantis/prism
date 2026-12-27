import AppKit
import PrismUI
import Network
import PrismChat
import PrismRuntime

@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate {
    private let options = LaunchOptions.current
    private var app: AppModel!
    private var menu: MainMenu?
    private var trackers: [Tracker] = []
    private var network: NWPathMonitor?
    #if DEBUG || AUTOMATION
        private var automation: AutomationServer?
    #endif

    /// Starts the app. It returns when the app quits.
    public static func run() {
        let application = PrismApplication.shared
        let delegate = AppDelegate()
        application.setActivationPolicy(delegate.options.isBackground ? .accessory : .regular)
        if delegate.options.isBackground { Clipboard.board = NSPasteboard(name: .init("prism-background-\(getpid())")) }
        application.delegate = delegate
        withExtendedLifetime(delegate) { application.run() }
    }

    public func applicationWillFinishLaunching(_ notification: Notification) {
        app = AppModel(options: options)
        PrismActions.app = app
        #if DEBUG || AUTOMATION
            if let path = options.automationSocket {
                automation = AutomationServer(app: app, path: path)
                automation?.start()
            }
        #endif
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        // A link that starts the app opens its window before this.
        if app.windows.isEmpty, options.isBackground || app.settings[Settings.showWindowAtLaunch] { app.openWindow() }
        Stats.markLaunched()
        // AppKit prepares its own Edit menu items when there is a menu at launch, which holds up the window.
        menu = MainMenu(app: app)
        _ = app.signals
        Task {
            let isRestored = await reopenWindows()
            await app.chat.start()
            if !isRestored { await reopenLastConversation() }
            app.hasReopened = true
        }
        trackers = [
            Tracker { [weak self] in self?.app.followAddress() },
            Tracker { [weak self] in self?.updateBadge() },
            Tracker { [weak self] in self?.updatePresence() },
            Tracker { [weak self] in self?.updateQuickAskShortcut() },
            Tracker { [weak self] in
                guard let app = self?.app, app.chat.status == .disconnected else { return }
                app.voice.connectionLost()
            },
        ]
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(wake), name: NSWorkspace.didWakeNotification, object: nil)
        watchNetwork()
        quitOnSignal()
        if !options.isBackground { Task { ApplicationsFolder.offerMove(settings: app.settings) } }
    }

    public func application(_ application: NSApplication, open urls: [URL]) {
        for link in urls.compactMap(AppLink.init) { app.open(link) }
    }

    private var signalSource: (any DispatchSourceSignal)?

    /// The installer ends the app with a signal. The app then saves its windows and drafts, as it does for ⌘Q.
    private func quitOnSignal() {
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler { NSApp.terminate(nil) }
        source.resume()
        signalSource = source
    }

    // MARK: Presence

    private var menuBarItem: MenuBarItem?
    private var quickAskShortcut: GlobalShortcut?

    private func updatePresence() {
        let presence = app.settings[Settings.presence]
        guard !options.isBackground else { return }
        let policy: NSApplication.ActivationPolicy = presence == .menuBar ? .accessory : .regular
        if NSApp.activationPolicy() != policy { NSApp.setActivationPolicy(policy) }
        if presence == .dock { menuBarItem = nil } else if menuBarItem == nil { menuBarItem = MenuBarItem(app: app) }
    }

    private func updateQuickAskShortcut() {
        let shortcut = Shortcut(text: app.settings[Settings.quickAskShortcut])
        guard !options.isBackground else { return }
        quickAskShortcut = nil
        quickAskShortcut = shortcut.flatMap { GlobalShortcut($0) { [weak self] in self?.app.quickAsk.toggle() } }
    }

    // MARK: Windows

    /// Puts the windows back as they were when the app quit. False when there is nothing to put back.
    private func reopenWindows() async -> Bool {
        guard let states = await app.store.get([WindowState].self, "windows", in: .state), !states.isEmpty, let first = app.windows.first else { return false }
        await app.store.remove("windows", in: .state)
        guard first.model.isFresh else { return true }
        states[0].apply(to: first)
        for state in states.dropFirst() { state.apply(to: app.openWindow()) }
        first.present()
        return true
    }

    /// The conversation that was open when the app ended without a quit.
    private func reopenLastConversation() async {
        guard let window = app.windows.first?.model, window.isFresh, window.page == .chat, window.composer.text.isEmpty else { return }
        let last = await app.store.get(String.self, "last-thread", in: .state)
        // The person can have chosen something while the copy was read.
        guard window.isFresh, let last, app.chat.agent?.threadMode != .single, app.chat.threads.contains(where: { $0.id == last }) else { return }
        window.open(thread: last)
    }

    @objc private func wake() { Task { await app.chat.wake() } }

    /// Tries again at once when the Mac gets its network back.
    private func watchNetwork() {
        let monitor = NWPathMonitor()
        monitor.pathUpdateHandler = { [weak self] path in
            guard path.status == .satisfied else { return }
            Task { @MainActor in
                guard let app = self?.app, app.chat.status == .disconnected else { return }
                await app.chat.reconnect()
            }
        }
        monitor.start(queue: .main)
        network = monitor
    }

    private func updateBadge() {
        let count = app.chat.waiting.count
        guard !options.isBackground else { return }
        NSApp.dockTile.badgeLabel = app.settings[Settings.dockBadge] && count > 0 ? String(count) : nil
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
    public func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if !hasVisibleWindows { app.openWindow() }
        return false
    }

    /// Another client can turn an extension on or off, and no event tells it.
    public func applicationDidBecomeActive(_ notification: Notification) {
        if app.chat.isAgentLoaded { Task { await app.chat.loadCommands() } }
    }

    public func applicationWillTerminate(_ notification: Notification) { app.saveBeforeQuit() }
}
