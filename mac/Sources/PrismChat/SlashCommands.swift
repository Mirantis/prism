import Foundation
import PrismRuntime

/// A command that a person types after `/`. It runs through the runtime's API and is never sent as chat.
public struct SlashCommand: Sendable, Identifiable {
    public let name: String
    public let detail: String
    /// Returns the text to show, or nothing.
    let run: @MainActor @Sendable (SlashContext) async throws -> String?
    public var id: String { name }
}

@MainActor
public struct SlashContext {
    public let model: ChatModel
    public let thread: String
    public let arguments: String
    /// Opens a panel of the window.
    public let present: (Panel) -> Void
    public enum Panel: Sendable { case context(ContextBreakdown), changes(WorkspaceChanges), feedback }

    var words: [String] { arguments.split(whereSeparator: \.isWhitespace).map(String.init) }
}

extension ChatModel {
    /// The commands in the order the list shows them: Prism's own, then the extensions'.
    public var commands: [SlashCommand] {
        var list = SlashCommand.builtIn
        if canSendFeedback { list.append(.feedback) }
        list.append(.help)
        let names = Set(list.map(\.name) + ["/feedback"])
        return list + extensionCommands.map(SlashCommand.init).filter { !names.contains($0.name) }
    }

    public func commands(matching text: String) -> [SlashCommand] {
        guard text.hasPrefix("/"), !text.contains(where: \.isWhitespace) else { return [] }
        return commands.filter { $0.name.hasPrefix(text.lowercased()) }
    }

    /// Runs a line that starts with a command. False when no command has that name, so the line is chat.
    public func run(_ line: String, in thread: String, present: @escaping (SlashContext.Panel) -> Void) async -> Bool {
        let name = line.prefix { !$0.isWhitespace }
        if !commands.contains(where: { $0.name == name }) { await loadCommands() }
        guard let command = commands.first(where: { $0.name == name }) else { return false }
        let arguments = line.dropFirst(name.count).trimmingCharacters(in: .whitespacesAndNewlines)
        let conversation = conversation(thread)
        do {
            let result = try await command.run(SlashContext(model: self, thread: thread, arguments: arguments, present: present))
            if let result, !result.allSatisfy(\.isWhitespace) { conversation.addNote(result) }
        } catch {
            conversation.addNote(error.localizedDescription, isError: true)
        }
        return true
    }
}

extension SlashCommand {
    init(_ command: ExtensionCommand) {
        let hint = command.argumentHint.map { " (/\(command.name) \($0))" } ?? ""
        self.init(name: "/" + command.name, detail: command.description + hint) { context in
            let result = try await context.model.client.runExtensionCommand(command.name, arguments: context.arguments, thread: context.thread)
            return result.kind == "reply" ? result.text : nil
        }
    }

    static let builtIn = [skills, plugins, goal, compact, context, diff, update]

    static let skills = SlashCommand(name: "/skills", detail: "List available skills, or run one (/skills run <name>)") { context in
        let client = context.model.client
        switch context.words.first {
        case nil, "list":
            let skills = try await client.skills(thread: context.thread)
            guard !skills.isEmpty else { return "No skills available. Put SKILL.md bundles into the agent’s skills directory." }
            let lines = skills.map { skill in
                let source = switch skill.source {
                case "workspace": " *(workspace)*"
                case "plugin": skill.pluginId.map { " *(plugin: \($0))*" } ?? " *(plugin)*"
                default: ""
                }
                return "- **\(skill.name)** — \(skill.description)\(source)"
            }
            return "**Available skills** (\(skills.count))\n\n" + lines.joined(separator: "\n")
        case "run":
            // A name can have spaces.
            let name = context.arguments.dropFirst("run".count).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !name.isEmpty else { return "Usage: /skills run <name>." }
            try await client.runSkill(name, thread: context.thread)
            return "Running skill “\(name)”…"
        default: return "Usage: /skills [list] | /skills run <name>."
        }
    }

    static let plugins = SlashCommand(name: "/plugins", detail: "List installed plugins and what each contributes") { context in
        let plugins = try await context.model.client.plugins()
        guard !plugins.isEmpty else { return "No plugins installed. Put an Agent Plugins folder into the agent’s plugins directory." }
        let lines = plugins.flatMap { plugin -> [String] in
            func names(_ title: String, _ list: [String]) -> [String] { list.isEmpty ? [] : ["    - \(title): " + list.map { "`\($0)`" }.joined(separator: ", ")] }
            let title = plugin.displayName.map { "**\($0)** (`\(plugin.id)`)" } ?? "**\(plugin.id)**"
            let parts = names("Skills", plugin.skills) + names("MCP servers", plugin.mcpServers) + names("Hooks", plugin.hooks ?? [])
            return ["- " + title + (plugin.version.map { " `v\($0)`" } ?? "") + (plugin.description.map { " — \($0)" } ?? "")]
                + (parts.isEmpty ? ["    - Contributes nothing"] : parts) + plugin.diagnostics.map { "    - **Problem:** \($0)" }
        }
        return "**Installed plugins** (\(plugins.count))\n\n" + lines.joined(separator: "\n")
    }

    static let goal = SlashCommand(name: "/goal", detail: "Set or manage a background goal (/goal <objective> | status | stop | pause | resume | list)") { context in
        let client = context.model.client
        let word = context.words.count == 1 ? context.words[0].lowercased() : nil
        if word == "list" {
            let goals = try await client.goals()
            return goals.isEmpty ? "No goals yet." : goals.map { "- [\($0.status)] \($0.objective.oneLine) (\($0.turnCount)/\($0.maxTurns) turns)" }.joined(separator: "\n")
        }
        let manages: Set<String> = ["status", "stop", "clear", "cancel", "off", "pause", "resume"]
        guard context.words.isEmpty || word.map(manages.contains) == true else {
            let goal = try await client.createGoal(thread: context.thread, objective: context.arguments)
            return "Goal set: “\(goal.objective.oneLine)”. The agent keeps working on it across up to \(goal.maxTurns) turns until it is done."
        }
        guard let goal = try await client.goal(thread: context.thread) else { return "No active goal in this conversation." }
        switch word {
        case "pause": return "Goal paused: “\(try await client.pauseGoal(goal.id).objective.oneLine)”."
        case "resume": return "Goal resumed: “\(try await client.resumeGoal(goal.id).objective.oneLine)”."
        case nil, "status":
            let budget = goal.tokenBudget.map { "\(goal.tokensUsed)/\($0) tokens" } ?? "\(goal.tokensUsed) tokens"
            return "- **Goal:** \(goal.objective.oneLine)\n- **Status:** \(goal.status)\n- **Turns:** \(goal.turnCount)/\(goal.maxTurns)\n- **Tokens:** \(budget)"
                + (goal.lastReason.map { "\n- **Last:** \($0.oneLine)" } ?? "")
        default: return "Goal stopped: “\(try await client.stopGoal(goal.id).objective.oneLine)”."
        }
    }

    static let compact = SlashCommand(name: "/compact", detail: "Summarize older history to free up context") { context in
        try await context.model.client.compact(thread: context.thread)
        return nil
    }

    static let context = SlashCommand(name: "/context", detail: "Show what fills the context") { context in
        context.present(.context(try await context.model.client.contextBreakdown(thread: context.thread)))
        return nil
    }

    static let diff = SlashCommand(name: "/diff", detail: "Show the uncommitted changes in the conversation's folder") { context in
        let changes = try await context.model.client.changes(thread: context.thread)
        if changes.files.isEmpty { return "There are no uncommitted changes in `\(changes.workspaceRoot)`." }
        context.present(.changes(changes))
        return nil
    }

    static let update = SlashCommand(name: "/update", detail: "Check for a newer Prism release and install it") { context in
        let status = try await context.model.client.updateStatus()
        guard status.enabled else {
            return switch status.reason {
            case "disabled_by_env": "Updates are turned off for this runtime (DISABLE_UPDATER is set)."
            case "dev_build": "This is a development build, so there is no release to update to."
            default: "This runtime updates by other means, such as a new image."
            }
        }
        if status.applying { return "An update is already in progress." }
        do {
            let version = try await context.model.client.applyUpdate()
            return "Updating to \(version). The runtime restarts when the download is done."
        } catch let error as RuntimeError where error.isConflict { return error.message }
    }

    static let feedback = SlashCommand(name: "/feedback", detail: "Send feedback to the Prism team or report a bug") { context in
        context.present(.feedback)
        return nil
    }

    static let help = SlashCommand(name: "/help", detail: "List all commands") { context in
        context.model.commands.map { "- **\($0.name)** — \($0.detail)" }.joined(separator: "\n")
    }
}

extension String {
    var oneLine: String { split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.joined(separator: " ") }
}
