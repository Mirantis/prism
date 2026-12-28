import Foundation

/// How this run of the app behaves. A development build stays in the background unless `--show` is given.
struct LaunchOptions: Sendable {
    /// No window on a display, no Dock icon, no menu bar item, no sound, no notification and no shortcut that
    /// works in other apps.
    var isBackground: Bool
    var automationSocket: String?
    var settingsFile: URL
    var canWriteSettings: Bool
    var themesFolder: URL
    var dataFolder: URL
    /// `PRISM_HTTP_URL`, which goes before the settings file.
    var address: String?
    /// Where the installer puts the runtime.
    var runtimeFolder: URL
    /// The runtime's installer, which the app holds.
    var installer: URL?
    /// A background run updates itself only in the test of updates.
    var allowsUpdates: Bool
    /// The address of a runtime that the installer put on this Mac.
    var installedAddress = standardAddress

    static let current = LaunchOptions(environment: ProcessInfo.processInfo.environment, arguments: CommandLine.arguments)

    init(environment: [String: String], arguments: [String]) {
        #if DEBUG || AUTOMATION
            automationSocket = environment["PRISM_AUTOMATION"]
            isBackground = !arguments.contains("--show")
            allowsUpdates = !isBackground || environment["PRISM_TEST_UPDATES"] == "1"
            if let address = environment["PRISM_INSTALLED_ADDRESS"] { installedAddress = address }
            installer = environment["PRISM_INSTALLER"].map { URL(filePath: $0) } ?? Bundle.main.url(forResource: "install", withExtension: "sh")
        #else
            automationSocket = nil
            isBackground = false
            allowsUpdates = true
            installer = Bundle.main.url(forResource: "install", withExtension: "sh")
        #endif
        let home = URL.homeDirectory.appending(path: ".prism")
        runtimeFolder = environment["PRISM_HOME"].map { URL(filePath: $0) } ?? home
        settingsFile = environment["PRISM_SETTINGS"].map { URL(filePath: $0) } ?? home.appending(path: "settings.json")
        canWriteSettings = !isBackground || environment["PRISM_SETTINGS"] != nil
        themesFolder = settingsFile.deletingLastPathComponent().appending(path: "themes")
        address = environment["PRISM_HTTP_URL"].flatMap { $0.isEmpty ? nil : $0 }
        let support = URL.applicationSupportDirectory.appending(path: "Prism")
        dataFolder = environment["PRISM_APP_DATA"].map { URL(filePath: $0) } ?? (isBackground ? support.appending(path: "Development") : support)
    }

    static let standardAddress = "http://localhost:3003"
}
