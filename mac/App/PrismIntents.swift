import AppIntents
import PrismApp

struct AskPrism: AppIntent {
    static let title: LocalizedStringResource = "Ask Prism"
    static let description = IntentDescription("Sends a message in a new conversation and gives the reply.")

    @Parameter(title: "Message", inputOptions: .init(multiline: true), requestValueDialog: "What do you want to ask?")
    var message: String

    static var parameterSummary: some ParameterSummary { Summary("Ask Prism \(\.$message)") }

    func perform() async throws -> some IntentResult & ReturnsValue<String> & ProvidesDialog {
        let reply = try await PrismActions.ask(message)
        return .result(value: reply, dialog: IntentDialog(stringLiteral: PrismActions.plain(reply)))
    }
}

struct NewConversation: AppIntent {
    static let title: LocalizedStringResource = "New Conversation"
    static let description = IntentDescription("Opens Prism with an empty conversation.")
    static let openAppWhenRun = true

    @Parameter(title: "Text")
    var text: String?

    @MainActor func perform() async throws -> some IntentResult {
        try await PrismActions.newConversation(text: text ?? "")
        return .result()
    }
}

struct OpenConversation: AppIntent {
    static let title: LocalizedStringResource = "Open Conversation"
    static let description = IntentDescription("Opens a conversation in Prism.")
    static let openAppWhenRun = true

    @Parameter(title: "Conversation")
    var conversation: ConversationEntity

    static var parameterSummary: some ParameterSummary { Summary("Open \(\.$conversation)") }

    @MainActor func perform() async throws -> some IntentResult {
        try await PrismActions.open(conversation: conversation.id)
        return .result()
    }
}

struct ConversationEntity: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Conversation"
    static let defaultQuery = ConversationQuery()

    let id: String
    let title: String

    var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(title)") }
}

struct ConversationQuery: EntityStringQuery {
    @MainActor private func all() async throws -> [ConversationEntity] {
        try await PrismActions.conversations().map { ConversationEntity(id: $0.id, title: $0.title) }
    }

    func entities(for ids: [String]) async throws -> [ConversationEntity] { try await all().filter { ids.contains($0.id) } }
    func entities(matching text: String) async throws -> [ConversationEntity] { try await all().filter { $0.title.localizedCaseInsensitiveContains(text) } }
    func suggestedEntities() async throws -> [ConversationEntity] { Array(try await all().prefix(20)) }
}

struct PrismShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: AskPrism(), phrases: ["Ask \(.applicationName)"], shortTitle: "Ask Prism", systemImageName: "bubble.left.and.text.bubble.right")
        AppShortcut(intent: NewConversation(), phrases: ["New \(.applicationName) conversation"], shortTitle: "New Conversation", systemImageName: "square.and.pencil")
        AppShortcut(intent: OpenConversation(), phrases: ["Open a \(.applicationName) conversation"], shortTitle: "Open Conversation", systemImageName: "bubble.left")
    }
}
