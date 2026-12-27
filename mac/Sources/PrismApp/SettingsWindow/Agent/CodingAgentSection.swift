import PrismRuntime
import PrismUI
import SwiftUI

/// What the tasks of one coding agent run on, and the way to change it.
struct CodingAgentSection: View {
    let agent: CodingAgent
    let used: Int?
    let signIn: () -> Void
    let signOut: () -> Void
    @Environment(\.theme) private var theme

    private var name: CodingAgentName { CodingAgentName(agent.agent) }
    private var isSignedOut: Bool { agent.subscription && agent.account == nil }

    private var state: (title: String, note: String?) {
        guard agent.subscription else { return ("Uses the runtime’s own models", "Sign in to run it on your \(name.provider) plan.") }
        guard let account = agent.account else { return ("Signed out", "Its work fails until you sign in again.") }
        return ("Runs on your \(name.provider) plan", [account.plan.capitalized, account.email].filter { !$0.isEmpty }.joined(separator: " · "))
    }

    var body: some View {
        Section(agent.name) {
            if agent.available {
                LabeledContent {
                    HStack {
                        // Signed out with a subscription still chosen, signing out goes back to the runtime's models.
                        if agent.subscription, agent.account != nil || !agent.forced {
                            ConfirmButton(id: "sign-out:" + agent.agent, title: isSignedOut ? "Use the Runtime’s Models" : "Sign Out", question: question, action: signOut)
                        }
                        if !agent.subscription || isSignedOut { PressButton("sign-in:" + agent.agent, "Sign In…", action: signIn) }
                    }
                } label: { SettingLabel(title: state.title, note: state.note) }
                .control("coding-agent:" + agent.agent, agent.name, value: agent.account != nil && agent.subscription ? "signed-in" : isSignedOut ? "needs-sign-in" : "signed-out")
                if let used {
                    LabeledContent("Plan used") {
                        HStack {
                            ProgressView(value: Double(min(used, 100)), total: 100).frame(width: 140).tint(used >= 100 ? theme.err.color : nil)
                            Text("\(used) %").monospacedDigit()
                        }
                    }
                }
            } else { Text("Not installed where the runtime runs.").foregroundStyle(theme.secondary.color) }
        }
    }

    private var question: String {
        agent.forced ? "This runtime always runs \(agent.name) on your subscription, so its work fails until you sign in again. Sign out of \(name.provider)?"
            : "\(agent.name) goes back to the runtime’s models. Sign out of \(name.provider)?"
    }
}
