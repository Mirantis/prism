# What each client has alone

The web UI, the terminal UI and the Mac app have the same features, apart from the ones below.
Add a line here when a feature goes to one client, and say why.

## The Mac app has, and the others do not

| Feature | Reason |
|---|---|
| Quick Ask, its global shortcut and its screenshots | A page and a terminal cannot open over other apps |
| Windows, tabs and a conversation in a window of its own | The browser and the terminal have their own |
| Notifications, sounds, the Dock badge and the menu bar item | They are parts of macOS |
| Actions for Shortcuts and Spotlight, and `prism://` links | They are parts of macOS |
| A copy of recent conversations on disk | The app opens before the runtime answers |
| Installing a runtime | The other clients come with one |
| Changing a shortcut | Mac apps offer it |

## The other clients have, and the Mac app does not

| Feature | Client | Reason |
|---|---|---|
| `/clear`, `/usage` | Terminal | New Conversation and the Activity page do the same |
| `/rename`, `/model`, `/heartbeat-model`, `/task-model`, `/model-mode`, `/heartbeat` | Terminal | Settings and the Tasks page have them |
| Overview page | Web | The sidebar's foot has the agent's state, and an empty conversation has suggestions |
| Setup checklist | Web | The app asks for what is missing where it is used |
| `/attach`, `/detach`, `/save`, `/copy` | Terminal | The app has drop, paste, drag out, Save As and Copy |
| `/theme`, `/config`, `/tasks`, `/webhooks`, `/extensions`, `/agent-guide` | Terminal | They open panels, and ⌘K opens the same pages |
| `$EDITOR` for a document | Terminal | The app has an editor |
| `--worktree` | Terminal | It starts from a shell in the repository |
| The themes `terminal`, `dark-ansi` and `light-ansi` | Terminal | They take the terminal's own colours |

## The same feature in another place

| Web UI | Mac app |
|---|---|
| Tasks, Webhooks | Tasks |
| Activity, Spending | Activity |
| Profile with the heartbeat, Channels, Coding agents, Extensions | Settings |
| Taking control in the panel beside the conversation | The computer fills the window, and the conversation is back when control is |
| The context meter in the message field | **Conversation → Show Context Usage**, ⌘K and `/context` |
