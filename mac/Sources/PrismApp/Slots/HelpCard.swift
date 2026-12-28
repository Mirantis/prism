import PrismGeneratedUI
import PrismRuntime
import PrismUI
import SwiftUI

/// The agent asks a person to do a step on its computer, or to sign in to a website.
struct HelpCard: View {
    let app: AppModel
    let help: ComputerHelp
    /// The viewer that has control, beside a computer's screen.
    var client: String?
    @State private var user = ""
    @State private var password = ""
    @State private var isBusy = false
    @State private var error: String?
    @Environment(\.theme) private var theme

    private var isWaiting: Bool { help.status == "waiting" }
    private var asksForSignIn: Bool { help.credentials == true }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: symbol).foregroundStyle(isWaiting ? theme.warn.color : theme.secondary.color)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).fontWeight(.semibold).foregroundStyle(theme.strong.color)
                    Text(help.reason).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true)
                }
            }
            .control("help", title, value: help.status)
            if isWaiting, asksForSignIn { form } else if isWaiting { guidance }
            if isWaiting { buttons }
            if let error { Text(error).foregroundStyle(theme.err.color) }
        }
        .padding(16)
        .frame(maxWidth: 460, alignment: .leading)
        .background(theme.card.color, in: .rect(cornerRadius: 14))
        .overlay { RoundedRectangle(cornerRadius: 14).stroke(theme.border.color) }
        .disabled(isBusy)
    }

    /// Prism empties password fields in its own browser alone.
    private var guidance: some View {
        Text("Take control, do this step, and press Esc or “I’m Done”. Prism is stopped while you work there and can’t see the screen. "
            + (help.computer == ComputerSummary.localID ? "Submit a sign-in before you finish: what is left in a password field is cleared." : "Submit the sign-in, or clear private fields, before you return control."))
            .font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true)
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let site = help.site { Text(site).fontWeight(.medium).textSelection(.enabled) }
            if help.credentialFields != "password" {
                TextField("Username", text: $user).control("help-user", "Username", value: user, fill: { user = $0 })
            }
            SecureField("Password", text: $password).onSubmit(signIn).control("help-password", "Password", value: password.isEmpty ? "" : "filled", fill: { password = $0 })
            Label("Your credentials are used to sign in to this website. Prism stays paused during sign-in.", systemImage: "lock")
                .font(.caption).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true)
        }
        .textFieldStyle(.roundedBorder)
    }

    private var buttons: some View {
        HStack(spacing: 8) {
            if asksForSignIn {
                PressButton("help-sign-in", isBusy ? "Signing in…" : "Sign In", action: signIn).buttonStyle(UIButtonStyle(kind: .primary)).disabled(password.isEmpty)
            } else {
                // Beside the screen there is nothing to open.
                if client == nil { PressButton("help-open", "Open Computer") { app.currentWindow?.model.showComputer(help.computer) }.buttonStyle(UIButtonStyle(kind: .primary)) }
            }
            if !asksForSignIn || client != nil { PressButton("help-done", "I’m Done") { resolve("continue") }.buttonStyle(UIButtonStyle()) }
            PressButton("help-dismiss", "Dismiss") { resolve("dismiss") }.buttonStyle(.borderless)
        }
    }

    private var symbol: String {
        switch help.status {
        case "dismissed": "xmark.circle"
        case "continued": "checkmark.circle"
        default: asksForSignIn ? "lock" : "display"
        }
    }

    private var title: String {
        switch help.status {
        case "dismissed": "Computer help dismissed"
        case "continued": "Computer help completed"
        default: asksForSignIn ? "Prism needs a sign-in" : "Prism needs your help on its computer"
        }
    }

    private func signIn() {
        guard !password.isEmpty else { return }
        run { [user, password] in
            try await app.chat.client.signIn(help: help.id, user: user, password: password)
            self.user = ""
            self.password = ""
        }
    }

    private func resolve(_ action: String) { run { try await app.chat.client.answerHelp(help.id, action: action, client: client) } }

    private func run(_ work: @escaping () async throws -> Void) {
        isBusy = true
        error = nil
        Task {
            do { try await work() } catch { self.error = error.localizedDescription }
            isBusy = false
        }
    }
}
