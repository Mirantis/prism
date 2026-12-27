import PrismUI
import SwiftUI

/// One part of the Settings window.
struct SettingsContent: View {
    let app: AppModel
    let model: SettingsModel
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            if let problem = app.settings.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(theme.warn.color).padding(12)
                    .control("settings-problem", problem)
            }
            pane.formStyle(.grouped).scrollContentBackground(.hidden).id(model.pane)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder private var pane: some View {
        switch model.pane {
        case .general: GeneralPane(app: app)
        case .interface: InterfacePane(app: app)
        case .text: TextPane(app: app)
        case .quickAsk: QuickAskPane(app: app)
        case .notifications: NotificationsPane(app: app)
        case .keyboard: KeyboardPane(app: app)
        case .voice: VoicePane(app: app)
        case .runtime: RuntimePane(app: app)
        case .profile: ProfilePane(app: app)
        case .models: ModelsPane(app: app)
        case .channels: ChannelsPane(app: app)
        case .codingAgents: CodingAgentsPane(app: app)
        case .extensions: ExtensionsPane(app: app)
        case .skills: SkillsPane(app: app)
        }
    }
}
