/// Every setting of the app, with the default that it has when the file does not name it.
enum Settings {
    static let httpURL = Setting("httpUrl", "", shared: true)
    static let sharedLightTheme = Setting("lightTheme", "", shared: true)
    static let sharedDarkTheme = Setting("darkTheme", "", shared: true)

    // Interface
    static let appearance = Setting("appearance", Appearance.auto)
    static let lightTheme = Setting("lightTheme", "")
    static let darkTheme = Setting("darkTheme", "")
    static let interfaceStyle = Setting("interfaceStyle", InterfaceStyle.glass)
    static let tintInterface = Setting("tintInterface", true)
    static let windowTransparency = Setting("windowTransparency", 0.0)
    static let backgroundBlur = Setting("backgroundBlur", false)
    static let inactiveWindow = Setting("inactiveWindow", InactiveWindow.system)
    static let density = Setting("density", Density.comfortable)
    static let conversationWidth = Setting("conversationWidth", ConversationWidth.normal)
    static let toolbar = Setting("toolbar", ToolbarVisibility.always)
    static let sidebarTextSize = Setting("sidebarTextSize", 0.0)
    /// A smaller size means the size of the system.
    static let smallestSidebarText = 9.0
    static let swipeSidebar = Setting("swipeSidebar", true)
    static let animation = Setting("animation", AnimationStyle.snappy)
    static let controlJK = Setting("controlJK", false)

    // Text
    static let messageFont = Setting("messageFont", "")
    static let messageSize = Setting("messageSize", 14.0)
    static let lineHeight = Setting("lineHeight", 1.32)
    static let codeFont = Setting("codeFont", "")
    static let codeSize = Setting("codeSize", 12.5)
    static let ligatures = Setting("ligatures", true)
    static let copyOnSelect = Setting("copyOnSelect", false)
    static let appLinks = Setting("appLinks", LinkPolicy.ask)
    static let trustedLinks = Setting("trustedLinks", [String]())

    // Quick Ask
    static let quickAskShortcut = Setting("quickAskShortcut", "")
    static let quickAskClosesOnBlur = Setting("quickAskClosesOnBlur", true)
    static let quickAskDisplay = Setting("quickAskDisplay", QuickAskDisplay.pointer)
    static let quickAskPosition = Setting("quickAskPosition", QuickAskPosition.center)
    static let quickAskWidth = Setting("quickAskWidth", 640.0)
    static let quickAskHeight = Setting("quickAskHeight", 460.0)

    // Notifications
    static let notifyReply = Setting("notifyReply", true)
    static let notifyQuestion = Setting("notifyQuestion", true)
    static let notifyFailure = Setting("notifyFailure", true)
    static let notifyScheduled = Setting("notifyScheduled", true)
    static let dockBadge = Setting("dockBadge", true)
    static let sounds = Setting("sounds", true)
    static let soundVolume = Setting("soundVolume", 0.6)

    // General
    static let showWindowAtLaunch = Setting("showWindowAtLaunch", true)
    static let presence = Setting("presence", Presence.both)
    static let checkForUpdates = Setting("checkForUpdates", true)
    static let downloadUpdates = Setting("downloadUpdates", true)
    static let defaultFolder = Setting("defaultFolder", "")
    static let staysOutOfApplications = Setting("staysOutOfApplications", false)

    // Keyboard
    static let shortcuts = Setting("shortcuts", [String: String]())
    static let sendWith = Setting("sendWith", SendKey.return)

    // Voice
    static let microphone = Setting("microphone", "")
    static let speaker = Setting("speaker", "")
}

enum Appearance: String, SettingChoice {
    case auto, light, dark
    var title: String { switch self { case .auto: "Auto"; case .light: "Light"; case .dark: "Dark" } }
}

enum InterfaceStyle: String, SettingChoice {
    case glass, solid
    var title: String { self == .glass ? "Glass" : "Solid" }
}

enum InactiveWindow: String, SettingChoice {
    case system, unchanged
    var title: String { self == .system ? "Follow macOS" : "Unchanged" }
}

enum Density: String, SettingChoice {
    case comfortable, compact
    var title: String { self == .comfortable ? "Comfortable" : "Compact" }
}

enum ConversationWidth: String, SettingChoice {
    case normal, narrow, full
    var title: String { switch self { case .normal: "Normal"; case .narrow: "Narrow"; case .full: "Full" } }
    var points: Double { switch self { case .normal: 720; case .narrow: 580; case .full: 4000 } }
}

enum ToolbarVisibility: String, SettingChoice {
    case always, hover, hidden
    var title: String { switch self { case .always: "Always Shown"; case .hover: "Shown on Hover"; case .hidden: "Hidden" } }
}

enum AnimationStyle: String, SettingChoice {
    case snappy, natural, off
    var title: String { switch self { case .snappy: "Snappy"; case .natural: "Natural"; case .off: "Off" } }
}

enum LinkPolicy: String, SettingChoice {
    case ask, always, never
    var title: String { switch self { case .ask: "Ask"; case .always: "Always Open"; case .never: "Never Open" } }
}

enum QuickAskDisplay: String, SettingChoice {
    case pointer, activeWindow, menuBar
    var title: String { switch self { case .pointer: "Display with Pointer"; case .activeWindow: "Display with Active Window"; case .menuBar: "Display with Menu Bar" } }
}

enum QuickAskPosition: String, SettingChoice {
    case center, top, bottom, left, right
    var title: String { switch self { case .center: "Center"; case .top: "Top Edge"; case .bottom: "Bottom Edge"; case .left: "Left Edge"; case .right: "Right Edge" } }
}

enum Presence: String, SettingChoice {
    case both, dock, menuBar
    var title: String { switch self { case .both: "Dock and Menu Bar"; case .dock: "Dock"; case .menuBar: "Menu Bar" } }
}

enum SendKey: String, SettingChoice {
    case `return`, commandReturn
    var title: String { self == .return ? "Return" : "⌘ Return" }
}
