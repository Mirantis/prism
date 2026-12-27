/// The parts of the Settings window. `words` are the names of the settings in each, for the search field.
enum SettingsPane: String, CaseIterable, Identifiable {
    case general, interface, text, quickAsk, notifications, keyboard, voice, runtime
    case profile, models, channels, codingAgents, extensions, skills

    static let app: [SettingsPane] = [.general, .interface, .text, .quickAsk, .notifications, .keyboard, .voice, .runtime]
    static let agent: [SettingsPane] = [.profile, .models, .channels, .codingAgents, .extensions, .skills]

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: "General"
        case .interface: "Interface"
        case .text: "Text"
        case .quickAsk: "Quick Ask"
        case .notifications: "Notifications"
        case .keyboard: "Keyboard"
        case .voice: "Voice"
        case .runtime: "Runtime"
        case .profile: "Profile"
        case .models: "Models"
        case .channels: "Channels"
        case .codingAgents: "Coding Agents"
        case .extensions: "Extensions"
        case .skills: "Skills and Plugins"
        }
    }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .interface: "macwindow"
        case .text: "textformat"
        case .quickAsk: "bolt.horizontal"
        case .notifications: "bell"
        case .keyboard: "keyboard"
        case .voice: "waveform"
        case .runtime: "server.rack"
        case .profile: "person.crop.circle"
        case .models: "cpu"
        case .channels: "number"
        case .codingAgents: "terminal"
        case .extensions: "puzzlepiece.extension"
        case .skills: "wand.and.stars"
        }
    }

    var words: [String] {
        switch self {
        case .general: ["Open at login", "Show a window when the app opens", "Show Prism in the Dock or menu bar", "Updates", "Default folder"]
        case .interface:
            ["Appearance", "Light theme", "Dark theme", "Glass or solid", "Tint", "Window transparency", "Background blur", "Inactive windows", "Density",
             "Conversation width", "Toolbar", "Sidebar text size", "Swipe to show the sidebar", "Animation", "Control J and K"]
        case .text: ["Message font", "Message size", "Line height", "Code font", "Code size", "Ligatures", "Copy on selection", "Links", "Trusted links"]
        case .quickAsk: ["Shortcut", "Close when it loses focus", "Display", "Position", "Width and height", "Hide during screen sharing"]
        case .notifications: ["Replies", "Questions", "Failures", "Scheduled messages", "Dock badge", "Sounds", "Volume"]
        case .keyboard: ["Shortcuts", "Send with Return"]
        case .voice: ["Microphone", "Speaker"]
        case .runtime: ["Address", "Connection", "Version", "Update", "Backup"]
        case .profile: ["Name", "Agent Guide", "Soul", "User", "Memory", "Vision", "Bootstrap", "Heartbeat", "Verbose replies", "Locked-in mode"]
        case .models: ["Chat model", "Heartbeat model", "Task model", "Automatic model selection", "ChatGPT sign-in"]
        case .channels: ["Slack", "Teams", "Heartbeat triggers"]
        case .codingAgents: ["Claude Code", "Codex", "Subscription", "Sign in"]
        case .extensions: ["Install", "Access", "Pages", "Commands"]
        case .skills: ["Skills", "Plugins", "MCP servers"]
        }
    }

    /// What a search found in this pane. `nil` means that the pane does not match.
    func matches(_ query: String) -> [String]? {
        guard !query.isEmpty else { return [] }
        let found = words.filter { $0.localizedStandardContains(query) }
        return found.isEmpty && !title.localizedStandardContains(query) ? nil : found
    }
}
