import PrismUI
import SwiftUI

/// The first screen on a Mac without Prism's runtime: install it, or use one on another computer.
struct SetupView: View {
    let app: AppModel
    let installer: RuntimeInstaller
    @State private var showsOutput = false
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 22) {
            PrismMark().frame(width: 54, height: 48)
            VStack(spacing: 8) {
                Text("Welcome to Prism").font(.system(size: 26, weight: .semibold)).foregroundStyle(theme.strong.color)
                Text("This app needs Prism’s agent, which runs in the background on your Mac. Your conversations and files stay on it.")
                    .foregroundStyle(theme.secondary.color).multilineTextAlignment(.center).frame(maxWidth: 420)
            }
            switch installer.state {
            case .idle: buttons("Install Prism")
            case .running(let line): progress(line)
            case .done: progress("Starting the agent…")
            case .failed(let reason):
                Label(reason, systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.err.color).frame(maxWidth: 460).control("setup-error", reason)
                buttons("Try Again")
            }
            if !installer.output.isEmpty { details }
        }
        .padding(30)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .control("setup", "Welcome to Prism")
    }

    private func buttons(_ title: String) -> some View {
        VStack(spacing: 10) {
            PressButton("setup-install", title, action: install).buttonStyle(.borderedProminent).controlSize(.large)
            PressButton("setup-address", "Use Prism on another computer…") { SettingsWindowController.show(app, pane: .runtime) }.buttonStyle(.link)
        }
    }

    private func progress(_ line: String) -> some View {
        VStack(spacing: 10) {
            ProgressView().controlSize(.small)
            Text(line).font(.callout).foregroundStyle(theme.secondary.color).lineLimit(1).truncationMode(.middle).frame(maxWidth: 460).control("setup-progress", line)
        }
    }

    private var details: some View {
        VStack(spacing: 8) {
            PressButton("setup-details", showsOutput ? "Hide Details" : "Show Details") { showsOutput.toggle() }.buttonStyle(.link).font(.callout)
            if showsOutput {
                ScrollView { Text(installer.output).font(.caption.monospaced()).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(10) }
                    .frame(maxWidth: 520, maxHeight: 160).background(theme.band.color, in: .rect(cornerRadius: 10))
            }
        }
    }

    private func install() {
        Task {
            await installer.install()
            guard installer.state == .done else { return }
            // The runtime makes its database at its first start.
            for _ in 0..<120 {
                if app.chat.status == .connected, app.chat.isAgentLoaded { return }
                await app.chat.reconnect()
                try? await Task.sleep(for: .milliseconds(500))
            }
            installer.didNotStart()
        }
    }
}
