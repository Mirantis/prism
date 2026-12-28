import PrismChat
import PrismRuntime

/// What the Shortcuts actions do. The app's bundle declares the actions, and they call these functions.
@MainActor
public enum PrismActions {
    static weak var app: AppModel?

    /// The running app, once it is connected. An action can start the app.
    private static func connected() async throws -> AppModel {
        for _ in 0..<150 {
            if let app, app.chat.isAgentLoaded { return app }
            try await Task.sleep(for: .milliseconds(100))
        }
        throw RuntimeError(message: "Prism is not connected to its agent.")
    }

    public static func ask(_ text: String) async throws -> String { try await connected().ask(text) }
    public static func newConversation(text: String) async throws { try await connected().open(.new(text: text)) }
    public static func open(conversation id: String) async throws { try await connected().open(.conversation(id)) }

    /// The conversations, newest first.
    public static func conversations() async throws -> [(id: String, title: String)] {
        try await connected().chat.threads.sorted { $0.updatedAt > $1.updatedAt }.map { ($0.id, $0.displayName) }
    }

    /// A reply without the marks of Markdown, to be read out.
    public nonisolated static func plain(_ text: String) -> String { Signals.plain(text) }
}
