import AppKit
import Observation
import PrismChat
import PrismRuntime
import PrismText
import PrismUI

/// What every window shares: the settings, the theme and the connection to the runtime.
@MainActor
@Observable
final class AppModel {
    let options: LaunchOptions
    let settings: SettingsStore
    private(set) var catalog: ThemeCatalog
    private(set) var chat: ChatModel
    /// The app's own data about the runtime that it uses now.
    var store: LocalStore { chat.store }
    /// True once the windows of the last run are back, so a window without a conversation can show the latest one.
    var hasReopened = false
    /// The Mac's own appearance, for the Auto setting.
    private(set) var isSystemLight = false
    private(set) var wantsContrast = false
    @ObservationIgnored private var watchers: [Any] = []
    @ObservationIgnored private var themeWatcher: FileWatcher?
    @ObservationIgnored private(set) var windows: [MainWindowController] = []
    @ObservationIgnored private(set) var uiWindows: [GeneratedUIWindowController] = []
    @ObservationIgnored private(set) lazy var voice = VoiceCenter(app: self)
    @ObservationIgnored private(set) lazy var signals = Signals(app: self)
    @ObservationIgnored private(set) lazy var updates = UpdateCenter(app: self)
    @ObservationIgnored private(set) lazy var quickAsk = QuickAskController(app: self)
    @ObservationIgnored private(set) lazy var installer = RuntimeInstaller(options: options)
    @ObservationIgnored var closedWindows: [String?] = []

    static let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "dev"

    init(options: LaunchOptions) {
        self.options = options
        let settings = SettingsStore(file: options.settingsFile, canWrite: options.canWriteSettings)
        self.settings = settings
        catalog = ThemeCatalog(customThemes: options.themesFolder)
        chat = Self.chat(at: Self.address(options, settings), options)
        readAppearance()
        listen()
        themeWatcher = FileWatcher(folder: options.themesFolder) { [weak self] in
            guard let self else { return }
            catalog = ThemeCatalog(customThemes: options.themesFolder)
        }
        watchers.append(NSApp.observe(\.effectiveAppearance) { [weak self] _, _ in Task { @MainActor in self?.readAppearance() } })
        watchers.append(NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.readAppearance() }
        })
    }

    private func readAppearance() {
        isSystemLight = NSApp.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) != .darkAqua
        wantsContrast = NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
    }

    // MARK: Runtime

    static func address(_ options: LaunchOptions, _ settings: SettingsStore) -> URL {
        let text = options.address ?? settings[Settings.httpURL]
        return text.isEmpty ? URL(string: options.installedAddress)! : url(of: text) ?? unusable
    }

    /// Stands for an address that names no computer. Nothing answers there, so no message goes to another runtime.
    private static let unusable = URL(string: "http://address.invalid")!

    /// The address that a text means, with `http://` when it has no scheme. `nil` when it names no computer.
    nonisolated static func url(of text: String) -> URL? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.contains(where: \.isWhitespace), let url = URL(string: text.contains("://") ? text : "http://" + text),
              ["http", "https"].contains(url.scheme?.lowercased()), url.host()?.isEmpty == false
        else { return nil }
        return url.absoluteString.hasSuffix("/") ? URL(string: String(url.absoluteString.dropLast())) : url
    }

    nonisolated static func problem(with address: String) -> String { "“\(address)” is not an address. Use one such as \(LaunchOptions.standardAddress)." }

    /// Why the address in use can't work.
    var addressProblem: String? {
        let text = options.address ?? settings[Settings.httpURL]
        return text.isEmpty || Self.url(of: text) != nil ? nil : Self.problem(with: text)
    }

    /// Each runtime has a file of its own, because its conversations, drafts and unsent messages mean nothing to another one.
    private static func chat(at address: URL, _ options: LaunchOptions) -> ChatModel {
        let name = address.absoluteString.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: ".-"))) ?? "runtime"
        return ChatModel(client: RuntimeClient(baseURL: address), store: LocalStore(file: options.dataFolder.appending(path: name + ".db")), version: version)
    }

    var address: URL { chat.client.baseURL }
    /// A folder means the same to the app and the runtime only when both are on this Mac.
    var isRuntimeLocal: Bool { ["localhost", "127.0.0.1", "::1", "[::1]"].contains(address.host() ?? "") }

    /// No runtime answers at the standard address, and none was installed here.
    var needsRuntime: Bool {
        guard chat.status != .connected, chat.agent == nil, address.absoluteString == options.installedAddress else { return false }
        return installer.state != .idle || chat.connectError != nil && !installer.isInstalled
    }

    /// An agent that keeps one conversation has no new ones.
    var canStartConversation: Bool { chat.agent?.threadMode != .single }
    var hasComputer: Bool { chat.agent?.hasComputer == true || chat.computer?.computers?.isEmpty == false }

    /// Connects to the address in the settings when it changed.
    func followAddress() {
        let next = Self.address(options, settings)
        guard next != address else { return }
        voice.connectionLost()
        let old = chat
        let new = Self.chat(at: next, options)
        chat = new
        listen()
        // The windows show conversations that the new runtime does not have.
        closedWindows = []
        uiWindows.forEach { $0.close() }
        for window in windows.map(\.model) + [quickAsk.model] { window.runtimeChanged() }
        Task {
            await old.stop()
            await new.start()
        }
    }

    private func listen() {
        chat.onMoment = { [weak self] moment in
            self?.voice.handle(moment)
            self?.signals.handle(moment)
        }
    }

    /// True until the person has seen, in any client, that the runtime sends usage data.
    private(set) var showsUsageNotice = false

    func readUsageNotice() async { showsUsageNotice = (try? await chat.client.telemetryNotice()) ?? false }

    func dismissUsageNotice() {
        showsUsageNotice = false
        Task { [client = chat.client] in try? await client.markTelemetryNoticeSeen() }
    }

    // MARK: Look

    var isLight: Bool {
        switch settings[Settings.appearance] {
        case .auto: isSystemLight
        case .light: true
        case .dark: false
        }
    }

    var theme: Theme { themeInUse(light: isLight) }

    /// The theme for one appearance: the app's own choice, or the one that the terminal UI has.
    func themeInUse(light isLight: Bool) -> Theme {
        let own = settings[isLight ? Settings.lightTheme : Settings.darkTheme]
        let slug = own.isEmpty ? settings[isLight ? Settings.sharedLightTheme : Settings.sharedDarkTheme] : own
        let name = slug.hasPrefix("custom:") ? String(slug.dropFirst(7)) : slug
        let theme = catalog.theme(name.isEmpty ? nil : name, light: isLight)
        return wantsContrast ? theme.withMoreContrast() : theme
    }

    var textStyle: TextStyle {
        TextStyle(baseSize: settings[Settings.messageSize], baseCodeSize: settings[Settings.codeSize],
                  lineHeight: max(0, settings[Settings.lineHeight] - 1), family: settings[Settings.messageFont],
                  codeFamily: settings[Settings.codeFont], ligatures: settings[Settings.ligatures],
                  compact: settings[Settings.density] == .compact)
    }

    // MARK: Windows

    @discardableResult
    func openWindow(thread: String? = nil, tabOf other: NSWindow? = nil) -> MainWindowController {
        // The new window can show a conversation that has a draft in another one.
        for composer in windows.map(\.model.composer) where composer.isUnsaved { composer.saveNow() }
        let controller = MainWindowController(app: self, thread: thread)
        windows.append(controller)
        if let other, let window = controller.window { other.addTabbedWindow(window, ordered: .above) }
        controller.present()
        return controller
    }

    func windowClosed(_ controller: MainWindowController) {
        windows.removeAll { $0 === controller }
        closedWindows.append(controller.model.thread)
    }

    /// Shows a chart, a table or a form of the agent in a window of its own.
    func openUI(of message: String, in conversation: Conversation) {
        let controller = uiWindows.first { $0.message == message } ?? GeneratedUIWindowController(app: self, conversation: conversation, message: message)
        if !uiWindows.contains(where: { $0 === controller }) { uiWindows.append(controller) }
        controller.show()
    }

    func closed(_ controller: GeneratedUIWindowController) { uiWindows.removeAll { $0 === controller } }

    /// The window that a command acts on.
    var currentWindow: MainWindowController? {
        windows.first { $0.window?.isKeyWindow == true && !options.isBackground } ?? windows.first { $0.window === NSApp.mainWindow } ?? windows.last
    }

    /// Shows a conversation, in the window that has it when there is one.
    func show(thread: String) {
        let controller = windows.first { $0.model.thread == thread } ?? currentWindow ?? openWindow(thread: thread)
        controller.model.open(thread: thread)
        controller.present()
    }

    func open(_ link: AppLink) {
        switch link {
        case .conversation(let id): show(thread: id)
        case .new(let text):
            let controller = currentWindow ?? openWindow()
            controller.model.newConversation(text: text)
            controller.present()
        }
    }

    /// Sends a message in a conversation of its own and waits for the reply.
    func ask(_ text: String) async throws -> String {
        let single = chat.agent?.threadMode == .single ? chat.threads.first?.id : nil
        let thread = if let single { single } else { try await chat.createThread().id }
        return try await chat.ask(text, in: thread)
    }

    // MARK: Quitting

    /// Saves what must survive a restart: the windows, the drafts and the reading positions. It returns when they are on
    /// disk, because the process ends right after.
    func saveBeforeQuit() {
        let states = windows.compactMap(WindowState.init)
        let drafts = windows.map(\.model.composer).filter(\.isUnsaved).map(\.draft)
        let positions = windows.compactMap(\.chat.position)
        let done = DispatchSemaphore(value: 0)
        Task.detached { [store] in
            await store.set(states, "windows", in: .state)
            for draft in drafts { await store.set(draft.value, draft.key, in: .draft) }
            for position in positions { await store.set(position.value, position.key, in: .position) }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 2)
    }
}
