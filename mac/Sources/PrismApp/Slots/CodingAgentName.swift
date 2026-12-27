/// The names of a coding agent and of the subscription that it signs in to.
struct CodingAgentName {
    let agent: String
    let provider: String
    let company: String

    init(_ id: String) {
        switch id {
        case "claude-code": (agent, provider, company) = ("Claude Code", "Claude", "Anthropic")
        case "codex": (agent, provider, company) = ("Codex", "ChatGPT", "OpenAI")
        default: (agent, provider, company) = (id, id, id)
        }
    }
}
