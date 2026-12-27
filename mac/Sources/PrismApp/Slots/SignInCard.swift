import PrismRuntime
import PrismUI
import SwiftUI

/// The agent asks for its coding agent to be signed in.
struct SignInCard: View {
    let app: AppModel
    let request: CodingAgentSignInRequest
    @Environment(\.theme) private var theme

    var body: some View {
        let name = CodingAgentName(request.agent)
        let isDone = request.status == "signed_in"
        VStack(alignment: .leading, spacing: 6) {
            PressButton("sign-in:" + request.agent, "Sign in to \(name.provider)") { app.currentWindow?.model.panel = .signIn(request.agent) } content: {
                HStack(spacing: 12) {
                    Image(systemName: "terminal").font(.system(size: 18)).foregroundStyle(theme.accent.color).frame(width: 32)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(isDone ? "Signed in to \(name.provider)" : "Sign in to \(name.provider)").fontWeight(.semibold).foregroundStyle(theme.strong.color)
                        Text(isDone ? "\(name.agent) runs on your \(name.provider) plan" : "Run \(name.agent) on your own \(name.provider) plan").foregroundStyle(theme.secondary.color)
                    }
                    Spacer()
                    Image(systemName: isDone ? "checkmark.circle.fill" : "chevron.right").foregroundStyle(isDone ? theme.ok.color : theme.secondary.color)
                }
                .padding(12)
                .background(theme.card.color, in: .rect(cornerRadius: 14))
                .overlay { RoundedRectangle(cornerRadius: 14).stroke(theme.border.color) }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .disabled(isDone)
            if !isDone { Text("Never paste a sign-in code into chat.").font(.caption).foregroundStyle(theme.secondary.color).padding(.leading, 4) }
        }
        .frame(maxWidth: 440)
    }
}
