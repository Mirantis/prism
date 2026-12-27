import AppKit
import PrismChat
import PrismUI

extension AppCommand {
    private static func hasThread(_ context: Context) -> Bool { context.window?.page == .chat && context.window?.thread != nil }
    private static func isChat(_ context: Context) -> Bool { context.window?.page == .chat }

    static let all: [AppCommand] = [
        AppCommand("check-for-updates", "Check for Updates…", .app, 0, symbol: "arrow.down.circle", isEnabled: { $0.app.updates.updater.canCheck }) { context in
            context.app.updates.updater.check()
            SettingsWindowController.show(context.app, pane: .general)
        },
        AppCommand("settings", "Settings…", .app, 1, Shortcut(","), symbol: "gearshape") { SettingsWindowController.show($0.app) },
        AppCommand("open-app", "Open Prism", .window, 1, symbol: "macwindow") { ($0.controller ?? $0.app.openWindow()).present() },
        AppCommand("quick-ask", "Quick Ask", .file, 0, symbol: "bolt.horizontal") { $0.app.quickAsk.toggle() },

        AppCommand("new-conversation", "New Conversation", .file, 0, Shortcut("n"), symbol: "square.and.pencil") { context in
            (context.controller ?? context.app.openWindow()).model.newConversation()
            context.controller?.present()
        },
        AppCommand("new-conversation-in-folder", "New Conversation in Folder…", .file, 0, Shortcut("n", [.command, .option]), symbol: "folder.badge.plus",
                   isEnabled: { $0.app.isRuntimeLocal }) { context in
            (context.controller ?? context.app.openWindow()).chooseFolder()
        },
        AppCommand("new-window", "New Window", .file, 1, Shortcut("n", [.command, .shift]), symbol: "macwindow.badge.plus") { $0.app.openWindow() },
        AppCommand("new-tab", "New Tab", .file, 1, Shortcut("t"), symbol: "plus.rectangle.on.rectangle") { $0.app.openWindow(tabOf: $0.controller?.window) },
        AppCommand("reopen-window", "Reopen Closed Window", .file, 1, Shortcut("t", [.command, .shift]), symbol: "arrow.uturn.backward",
                   isEnabled: { !$0.app.closedWindows.isEmpty }) { $0.app.openWindow(thread: $0.app.closedWindows.removeLast()) },
        AppCommand("attach", "Attach Files…", .file, 2, Shortcut("a", [.command, .shift]), symbol: "paperclip", isEnabled: isChat) { $0.controller?.chat.chooseFiles() },
        AppCommand("close", "Close", .file, 3, Shortcut("w")) { _ in (NSApp.keyWindow ?? NSApp.mainWindow)?.performClose(nil) },

        AppCommand("find", "Find in Conversation", .edit, 5, Shortcut("f"), symbol: "magnifyingglass", isEnabled: isChat) { $0.window?.startFinding() },
        AppCommand("find-next", "Find Next", .edit, 5, Shortcut("g"), isEnabled: { $0.window?.isFinding == true }) { $0.controller?.chat.findNext(1) },
        AppCommand("find-previous", "Find Previous", .edit, 5, Shortcut("g", [.command, .shift]), isEnabled: { $0.window?.isFinding == true }) { $0.controller?.chat.findNext(-1) },

        AppCommand("palette", "Search…", .view, 0, Shortcut("k"), symbol: "magnifyingglass") { context in
            (context.controller ?? context.app.openWindow()).model.panel = .palette
        },
        AppCommand("toggle-sidebar", "Show Sidebar", .view, 1, Shortcut("s", [.command, .control]), symbol: "sidebar.leading",
                   isOn: { $0.controller?.isSidebarShown == true }) { $0.controller?.toggleSidebar() },
        AppCommand("text-larger", "Make Text Larger", .view, 2, Shortcut("+"), symbol: "textformat.size.larger") { zoom($0.app, by: 1) },
        AppCommand("text-smaller", "Make Text Smaller", .view, 2, Shortcut("-"), symbol: "textformat.size.smaller") { zoom($0.app, by: -1) },
        AppCommand("text-standard", "Actual Size", .view, 2, Shortcut("0"), symbol: "textformat.size") { zoom($0.app, by: nil) },
        AppCommand("show-chat", "Conversations", .view, 3, Shortcut("1"), symbol: "bubble.left", isOn: { $0.window?.page == .chat }) { $0.window?.page = .chat },
        AppCommand("show-tasks", "Tasks", .view, 3, Shortcut("2"), symbol: "clock", isOn: { $0.window?.page == .tasks }) { $0.window?.page = .tasks },
        AppCommand("show-activity", "Activity", .view, 3, Shortcut("3"), symbol: "chart.bar", isOn: { $0.window?.page == .activity }) { $0.window?.page = .activity },
        AppCommand("show-computer", "Computer", .view, 3, Shortcut("4"), symbol: "display", isEnabled: { $0.app.hasComputer },
                   isOn: { $0.window?.page == .computer }) { $0.window?.page = .computer },
        AppCommand("toggle-computer", "Computer Beside Conversation", .view, 4, Shortcut("d", [.command, .option]), symbol: "sidebar.trailing", isEnabled: { $0.app.hasComputer && isChat($0) },
                   isOn: { $0.window?.computer != nil }) { $0.window?.toggleComputer() },

        AppCommand("next-conversation", "Next Conversation", .conversation, 0, Shortcut("\u{F701}", [.command, .option]), symbol: "chevron.down") { $0.window?.step(1) },
        AppCommand("previous-conversation", "Previous Conversation", .conversation, 0, Shortcut("\u{F700}", [.command, .option]), symbol: "chevron.up") { $0.window?.step(-1) },
        AppCommand("stop", "Stop Response", .conversation, 1, Shortcut("."), symbol: "stop.fill",
                   isEnabled: { context in context.window?.conversation.map { $0.turn != .idle } ?? false }) { context in
            guard let thread = context.window?.thread else { return }
            Task { await context.app.chat.cancel(thread) }
        },
        AppCommand("voice-chat", "Voice Chat", .conversation, 0, Shortcut("v", [.command, .option]), symbol: "phone", isEnabled: { $0.app.voice.call.status != .idle || isChat($0) },
                   isOn: { $0.app.voice.call.status != .idle }) {
            $0.app.voice.call.status == .idle ? $0.window?.startCall() : $0.app.voice.toggleCall(thread: nil)
        },
        AppCommand("dictate", "Dictate", .conversation, 0, Shortcut("d", [.command, .shift]), symbol: "mic", isEnabled: isChat, isOn: { $0.app.voice.dictation.status != .idle }) { context in
            if let window = context.window { context.app.voice.toggleDictation(into: window.composer) }
        },
        AppCommand("copy-reply", "Copy Last Reply", .conversation, 1, Shortcut("c", [.command, .shift]), symbol: "doc.on.doc", isEnabled: hasThread) { $0.controller?.chat.copyLastReply() },
        AppCommand("scroll-to-end", "Go to Latest Message", .conversation, 1, Shortcut("\u{F701}"), symbol: "arrow.down.to.line", isEnabled: hasThread) { $0.controller?.chat.scrollToEnd() },
        AppCommand("focus-composer", "Write a Message", .conversation, 1, Shortcut("l"), symbol: "character.cursor.ibeam", isEnabled: isChat) { $0.controller?.chat.focusComposer() },
        AppCommand("copy-link", "Copy Link to Conversation", .conversation, 1, nil, symbol: "link", isEnabled: hasThread) { context in
            if let id = context.window?.thread { Clipboard.copy(AppLink.url(of: id).absoluteString) }
        },
        AppCommand("compact", "Compact Conversation", .conversation, 2, nil, symbol: "rectangle.compress.vertical", isEnabled: hasThread) { $0.controller?.chat.runCommand("/compact") },
        AppCommand("context", "Show Context Usage", .conversation, 2, nil, symbol: "chart.pie", isEnabled: hasThread) { $0.controller?.chat.runCommand("/context") },
        AppCommand("changes", "Show Changes in Folder", .conversation, 2, nil, symbol: "plus.forwardslash.minus", isEnabled: hasThread) { $0.controller?.chat.runCommand("/diff") },
        AppCommand("open-in-window", "Open in New Window", .conversation, 3, Shortcut("o", [.command, .shift]), symbol: "macwindow", isEnabled: hasThread) {
            $0.app.openWindow(thread: $0.window?.thread)
        },

        AppCommand("feedback", "Send Feedback…", .help, 0, nil, symbol: "exclamationmark.bubble", isEnabled: { $0.app.chat.canSendFeedback }) { $0.window?.panel = .feedback },
        AppCommand("documentation", "Prism Documentation", .help, 0, nil, symbol: "book") { _ in
            NSWorkspace.shared.open(URL(string: "https://github.com/Mirantis/prism/blob/main/docs/mac-app.md")!)
        },
    ]

    private static func zoom(_ app: AppModel, by step: Double?) {
        guard let step else {
            app.settings[Settings.messageSize] = Settings.messageSize.standard
            app.settings[Settings.codeSize] = Settings.codeSize.standard
            return
        }
        app.settings[Settings.messageSize] = min(max(app.settings[Settings.messageSize] + step, 10), 28)
        app.settings[Settings.codeSize] = min(max(app.settings[Settings.codeSize] + step, 9), 26)
    }
}
