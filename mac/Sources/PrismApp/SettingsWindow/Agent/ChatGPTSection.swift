import PrismRuntime
import PrismUI
import SwiftUI

/// Signs the runtime in to a ChatGPT subscription. It shows only when that is the runtime's provider.
struct ChatGPTSection: View {
    let app: AppModel
    let status: Remote<ChatGPTSignIn>
    @State private var callback = ""
    @Environment(\.theme) private var theme

    var body: some View {
        if status.value?.enabled ?? (status.error != nil) {
            Section("ChatGPT subscription") {
                if let error = status.error {
                    LabeledContent {
                        PressButton("chatgpt-retry", "Try Again") { Task { await status.load() } }
                    } label: { Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color) }
                        .control("chatgpt-error", error)
                }
                if let value = status.value { account(value) }
            }
        }
    }

    @ViewBuilder private func account(_ value: ChatGPTSignIn) -> some View {
        LabeledContent(value.signedIn ? value.email ?? "Signed in" : value.signInPending ? "Waiting for the browser" : "Not signed in") {
            if value.signedIn {
                PressButton("chatgpt-sign-out", "Sign Out") { status.change { _ = try await app.chat.client.signOutChatGPT() } }
            } else {
                PressButton("chatgpt-sign-in", "Sign In") {
                    status.change { if let url = try await app.chat.client.startChatGPTSignIn() { LinkOpener.open(url, settings: app.settings, window: nil) } }
                }
            }
        }
        if value.signInPending, !value.signedIn {
            TextField("If the last page does not load, paste its address here", text: $callback).onSubmit(complete)
                .control("chatgpt-callback", "Address of the last page", value: callback, fill: { callback = $0 }, press: complete)
        }
    }

    private func complete() {
        let address = callback
        status.change { _ = try await app.chat.client.completeChatGPTSignIn(callback: address) }
    }
}
