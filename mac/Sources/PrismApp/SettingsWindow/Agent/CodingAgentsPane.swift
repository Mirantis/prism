import PrismRuntime
import PrismUI
import SwiftUI

struct CodingAgentsPane: View {
    private struct Accounts: Sendable { let agents: [CodingAgent]; let usage: [CodingAgentUsage] }

    let app: AppModel
    @State private var remote: Remote<Accounts>
    @State private var signingIn: String?
    @Environment(\.theme) private var theme

    init(app: AppModel) {
        self.app = app
        let client = app.chat.client
        _remote = State(initialValue: Remote { Accounts(agents: try await client.codingAgents(), usage: (try? await client.codingAgentUsage()) ?? []) })
    }

    var body: some View {
        if let signingIn {
            SignInSheet(app: app, agent: signingIn) {
                self.signingIn = nil
                Task { await remote.load() }
            }
        } else {
            Form {
                RemoteView(remote: remote) { value in
                    ForEach(value.agents) { agent in
                        CodingAgentSection(agent: agent, used: value.usage.first { $0.agent == agent.agent }?.usedPercent) { signingIn = agent.agent } signOut: {
                            remote.change { _ = try await app.chat.client.signOut(agent.agent) }
                        }
                    }
                    if value.agents.contains(where: \.available) {
                        Text("Use your own subscription only on an agent that nobody else uses. The terms of [Anthropic](https://code.claude.com/docs/en/legal-and-compliance) and [OpenAI](https://openai.com/policies/row-terms-of-use/) let only the subscriber use it, and a shared agent can get your account blocked.")
                            .font(.callout).foregroundStyle(theme.secondary.color)
                    }
                    if value.agents.isEmpty { Text("This runtime has no coding agent.").foregroundStyle(theme.secondary.color) }
                }
            }
        }
    }
}
