import PrismGeneratedUI
import PrismRuntime
import PrismUI
import SwiftUI

/// Signs a coding agent in to the person's own subscription. It continues a sign-in that is under way.
struct SignInSheet: View {
    private enum Phase { case loading, attempt(SignInAttempt), failed(String) }

    let app: AppModel
    let agent: String
    let close: () -> Void
    @State private var phase = Phase.loading
    @State private var code = ""
    @State private var isSending = false
    @State private var codeError: String?
    @Environment(\.theme) private var theme

    private var name: CodingAgentName { CodingAgentName(agent) }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Sign in to \(name.provider)").font(.title2.weight(.semibold)).foregroundStyle(theme.strong.color)
                Text("\(name.agent) does your agent’s multi-step work. Signed in, it runs on your own \(name.provider) plan instead of the deployment’s models.")
                    .foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true)
            }
            content.frame(maxWidth: .infinity, alignment: .leading)
            Divider()
            Label("You sign in on \(name.company)’s own page. Your password never reaches this app.", systemImage: "lock")
                .font(.callout).foregroundStyle(theme.secondary.color).fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                PressButton("sign-in-close", isSignedIn ? "Done" : "Cancel", action: close).keyboardShortcut(isSignedIn ? .defaultAction : .cancelAction)
            }
        }
        .padding(24)
        .frame(width: 460)
        .task { await resume() }
    }

    private var isSignedIn: Bool { if case .attempt(let attempt) = phase { attempt.status == "signed_in" } else { false } }

    @ViewBuilder private var content: some View {
        switch phase {
        case .loading: progress("Getting a sign-in link…")
        case .failed(let message): problem(message)
        case .attempt(let attempt):
            switch attempt.status {
            case "signed_in": Label("Signed in. \(name.agent) now runs on your \(name.provider) plan.", systemImage: "checkmark.circle.fill").foregroundStyle(theme.ok.color)
            case "failed": problem(attempt.error ?? "The sign-in failed.")
            case "expired": problem("The sign-in link expired.")
            case "checking": progress("Checking…")
            default: if isSending { progress("Checking…") } else { steps(attempt) }
            }
        }
    }

    private func progress(_ text: String) -> some View {
        HStack(spacing: 10) {
            ProgressView().controlSize(.small)
            Text(text)
        }
    }

    private func problem(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(text, systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color)
            PressButton("sign-in-again", "Get a New Link") { Task { await start() } }.buttonStyle(UIButtonStyle(kind: .primary))
        }
    }

    @ViewBuilder private func steps(_ attempt: SignInAttempt) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("1. Open \(name.provider)’s sign-in page.")
            if let url = attempt.url.flatMap(URL.init(string:)) {
                PressButton("sign-in-open", "Open Sign-In Page") { LinkOpener.open(url, settings: app.settings, window: nil) }.buttonStyle(UIButtonStyle(kind: .primary))
            }
            if let userCode = attempt.userCode {
                Text("2. Enter this code:")
                HStack {
                    Text(userCode).font(.system(size: 22, weight: .semibold, design: .monospaced)).textSelection(.enabled).foregroundStyle(theme.strong.color)
                    PressButton("sign-in-copy", "Copy code", symbol: "square.on.square") { Clipboard.copy(userCode) }.buttonStyle(.borderless)
                }
                Text("3. Allow access. This updates when you’re done.")
            } else {
                Text("2. Sign in, allow access, and paste the code it shows.")
                HStack {
                    TextField("Code", text: $code).font(.body.monospaced()).textFieldStyle(.roundedBorder).onSubmit { submit(attempt.id) }
                        .control("sign-in-code", "Code", value: code, fill: { code = $0 })
                    PressButton("sign-in-submit", "Sign In") { submit(attempt.id) }.disabled(code.allSatisfy(\.isWhitespace))
                }
                if let codeError { Text(codeError).foregroundStyle(theme.err.color) }
            }
        }
    }

    private func resume() async {
        if let running = try? await app.chat.client.codingAgents().first(where: { $0.agent == agent })?.attempt { phase = .attempt(running) } else { await start() }
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(3))
            guard case .attempt(let attempt) = phase, ["waiting", "checking"].contains(attempt.status), !isSending else { continue }
            await load(attempt.id)
        }
    }

    private func start() async {
        phase = .loading
        do { phase = .attempt(try await app.chat.client.startSignIn(agent)) } catch { phase = .failed(error.localizedDescription) }
    }

    private func load(_ id: String) async {
        do {
            phase = .attempt(try await app.chat.client.signIn(agent, id))
        } catch let error as RuntimeError where error.isMissing {
            phase = .failed("The sign-in link expired.")
        } catch {}
    }

    private func submit(_ id: String) {
        isSending = true
        codeError = nil
        Task {
            do {
                phase = .attempt(try await app.chat.client.sendSignInCode(agent, id, code: code.trimmingCharacters(in: .whitespacesAndNewlines)))
            } catch let error as RuntimeError where error.isConflict {
                await load(id)
            } catch {
                codeError = error.localizedDescription
            }
            isSending = false
        }
    }
}
