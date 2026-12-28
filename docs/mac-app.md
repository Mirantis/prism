# Mac app

Prism for Mac is a native app for your agent. It connects to the same runtime as the
web and terminal UIs, so your conversations are the same in all of them.

![Prism for Mac](images/mac-app.png)

It needs macOS 26 or later and a Mac with Apple silicon.

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/Mirantis/prism/main/install-mac.sh | bash
```

The script puts Prism in `/Applications`, or in `~/Applications` when you may not write
there. Run it again to repair or update the app. Set `PRISM_VERSION` to a
[release](https://github.com/Mirantis/prism/releases) tag to install that release.

You can also download `prism-<version>-mac-app.dmg` from a release and drag Prism to
Applications. macOS blocks the first start of a copy that you downloaded in a browser. Select
**Open Anyway** in **System Settings → Privacy & Security** to allow it.

To build the app yourself, see [mac/architecture.md](../mac/architecture.md#development).

The app opens the runtime at `http://localhost:3003`. When none answers, it offers to
install one on this Mac. To use a runtime on another computer, enter its address in
**Settings → Runtime**.

## Conversations

**⌘N** starts a conversation, and **⌥⌘N** starts one in a folder that you choose. The
folder choice needs a runtime on this Mac.

- **⌘K** finds conversations, pages, commands, skills and settings.
- **⌘F** finds text in the conversation.
- Type `/` in the message field for commands and skills. `/diff` shows the changes in the
  conversation's folder that are not committed.
- Drop or paste files to attach them. Click an attachment to preview it.
- **⇧⌘O** opens the conversation in a window of its own, and **⌘T** opens a tab.
- Right-click a table to copy it into a spreadsheet, or a chart to save it as a picture.

You can send a message while the agent works, and it reads it at its next step. **⌘.**
stops the agent.

## Quick Ask

Quick Ask is a small panel that opens over any app. Choose its shortcut in
**Settings → Quick Ask**. You can attach a picture of your screen, and the reply shows in
the panel. macOS asks for permission to record the screen, and can ask again after an update.

The Shortcuts app and Spotlight have the actions **Ask Prism**, **New Conversation** and
**Open Conversation**.

## Links

| Link | What it does |
|------|--------------|
| `prism://conversation/<id>` | Opens the conversation. **Conversation → Copy Link to Conversation** copies it. |
| `prism://new?text=<text>` | Starts a conversation with the text in the message field. You send it. |

## Settings

**⌘,** opens Settings. It has the agent's settings from the web UI, and these of the app:

- **Interface**: light and dark themes, glass or solid, density, conversation width.
- **Text**: the fonts and sizes of messages and code.
- **Notifications**: which messages notify you, the Dock badge and sounds.
- **Keyboard**: change any shortcut, and send with Return or ⌘Return.

The app starts with the light and dark themes of the terminal UI. Your
[custom themes](cli-reference.md#themes) work in both. The
[settings file](cli-reference.md#mac-app-settings) holds every choice.

## Updates

The app checks for updates each day and downloads them in the background. An update
installs when you quit, or when you press **Restart** in the notice. One press updates
the app and the runtime when both have a new version.

To go back to an earlier version, run the install script with `PRISM_VERSION`. Then turn
off **Settings → General → Download updates in the background**.

## Uninstall

Move Prism to the Trash. The agent stays, and so does `~/.prism`. To remove them too, see
[Uninstalling](installation.md#uninstalling).

## When something goes wrong

- **"Can’t reach Prism"**: check that the runtime runs, and that the address in
  **Settings → Runtime** is right.
- **The microphone does not work**: allow Prism in **System Settings → Privacy &
  Security → Microphone**.
- **The Quick Ask shortcut does nothing**: another app uses it. Choose a different one.
