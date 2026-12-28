import PrismRuntime
import PrismUI
import SwiftUI

struct ChannelsPane: View {
    let app: AppModel
    @State private var remote: Remote<[String: [ChannelWorkspace]]>
    @Environment(\.theme) private var theme

    static let platforms = [("slack", "Slack"), ("teams", "Microsoft Teams")]

    init(app: AppModel) {
        self.app = app
        let client = app.chat.client
        _remote = State(initialValue: Remote {
            async let slack = client.workspaces("slack")
            async let teams = client.workspaces("teams")
            return ["slack": try await slack, "teams": (try? await teams) ?? []]
        })
    }

    var body: some View {
        Form {
            RemoteView(remote: remote) { workspaces in
                ForEach(Self.platforms, id: \.0) { id, name in
                    ForEach(workspaces[id] ?? [], id: \.connectionId) { workspace in
                        ChannelSection(app: app, platform: id, name: name, workspace: workspace)
                        if id == "slack" { HeartbeatTriggerSection(app: app, connection: workspace.connectionId) }
                    }
                }
                if workspaces.values.allSatisfy(\.isEmpty) {
                    Text("No channel is set up. Set SLACK_BOT_TOKEN and SLACK_APP_TOKEN, or TEAMS_APP_ID, TEAMS_APP_PASSWORD and TEAMS_APP_TENANT_ID, in the runtime’s environment and restart it.")
                        .foregroundStyle(theme.secondary.color).control("channels-empty", "No channel is set up")
                }
            }
        }
    }
}
