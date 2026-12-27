import AppKit
import PrismChat
import PrismRuntime
import UserNotifications

/// Tells a person who looks at something else that the agent wrote, asks or failed: with a notification and a sound.
@MainActor
final class Signals: NSObject {
    enum Kind: String { case reply, question, failure, scheduled }

    private unowned let app: AppModel
    private var sound: NSSound?
    /// What a background run would have shown, for tests.
    private(set) var log: [(kind: Kind, thread: String, text: String)] = []

    init(app: AppModel) {
        self.app = app
        super.init()
        // Notifications need an app bundle, which a build from the command line does not have.
        if canNotify { UNUserNotificationCenter.current().delegate = self }
    }

    private var canNotify: Bool { !app.options.isBackground && Bundle.main.bundleIdentifier != nil }

    func handle(_ moment: ChatModel.Moment) {
        switch moment {
        case .reply(let message): tell(message.isScheduled ? .scheduled : .reply, message.threadId, message.content)
        case .question(let message): tell(.question, message.threadId, message.content)
        case .failed(let thread, let reason): tell(.failure, thread, reason)
        default: break
        }
    }

    private func isOn(_ kind: Kind) -> Bool {
        switch kind {
        case .reply: app.settings[Settings.notifyReply]
        case .question: app.settings[Settings.notifyQuestion]
        case .failure: app.settings[Settings.notifyFailure]
        case .scheduled: app.settings[Settings.notifyScheduled]
        }
    }

    private func tell(_ kind: Kind, _ thread: String, _ text: String) {
        guard isOn(kind) else { return }
        guard !app.options.isBackground else { return log.append((kind, thread, text)) }
        // The person sees the conversation already.
        let isSeen = NSApp.isActive && app.windows.contains { $0.model.thread == thread && $0.model.page == .chat && $0.window?.isKeyWindow == true }
        if isSeen { return kind == .reply ? () : play(kind) }
        play(kind)
        guard canNotify, !NSApp.isActive || kind != .reply else { return }
        let content = UNMutableNotificationContent()
        content.title = app.chat.threads.first { $0.id == thread }?.displayName ?? app.chat.agent?.name ?? "Prism"
        content.subtitle = kind == .question ? "Waits for your answer" : kind == .failure ? "Something failed" : ""
        content.body = Self.plain(text)
        content.threadIdentifier = thread
        content.userInfo = ["thread": thread]
        let center = UNUserNotificationCenter.current()
        Task {
            guard (try? await center.requestAuthorization(options: [.alert, .badge])) == true else { return }
            try? await center.add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
    }

    private func play(_ kind: Kind) {
        guard app.settings[Settings.sounds] else { return }
        sound = NSSound(named: kind == .question ? "Ping" : kind == .failure ? "Basso" : "Glass")
        sound?.volume = Float(app.settings[Settings.soundVolume])
        sound?.play()
    }

    /// The first lines without the marks of Markdown.
    nonisolated static func plain(_ text: String) -> String {
        let short = String(text.prefix(400)).replacing(/```[a-z]*\n?/, with: "").replacing(/(?m)^\s*(#+|[-*>])\s+/, with: "")
        let clean = (try? AttributedString(markdown: short, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))).map { String($0.characters) } ?? short
        return clean.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

extension Signals: UNUserNotificationCenterDelegate {
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard let thread = response.notification.request.content.userInfo["thread"] as? String else { return }
        await MainActor.run { app.show(thread: thread) }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions { [.banner, .list] }
}

extension Message {
    var isScheduled: Bool { [.heartbeat, .cronTask, .webhook].contains(triggeredBy) }
}
