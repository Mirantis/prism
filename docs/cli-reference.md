# CLI reference

Reference for `prism`, the Prism Agent terminal UI — flags, slash commands,
keyboard shortcuts, and the settings file. For a guided tour, see
**[Terminal UI](terminal-ui.md)**.

```
prism [command] [flags]
```

## Commands

| Command | Description |
|---------|-------------|
| `prism` | Start the terminal UI. |
| `prism update` | Check for a newer release and install it. The server downloads, verifies, and restarts; the command waits until the new version is up. |
| `prism acp` | Serve the Agent Client Protocol on standard input and output. An [editor](editors.md) starts it; you do not run it yourself. |
| `prism extension list` | List the installed [extensions](extensions.md) with their status, what each provides, and the hosts and environment variables each may use. |
| `prism extension install <file.wasm \| https URL>` | Install or update an extension. |
| `prism extension enable <id> [--yes]` | Turn an extension on. It first shows the hosts and environment variables the extension may use and asks you to approve them; with no terminal, `--yes` approves them. |
| `prism extension disable <id>`, `uninstall <id>` | Turn an extension off, or remove it. |

## Flags

| Flag | Description |
|------|-------------|
| `--resume` | Show a picker of previous conversations to resume, instead of starting fresh. An agent with [one conversation](web-ui.md#one-conversation) has nothing to pick, and `prism` opens that conversation. |
| `--resume <id>` | Open the conversation with this id. The picker shows each id. An unknown id prints an error and exits with a non-zero code. An agent with one conversation opens that conversation. |
| `--continue` | Open the most recently active conversation started in the current directory. When there is none, `prism` prints an error and exits with a non-zero code. An agent with one conversation opens that conversation, and an agent on another machine its most recently active one. |
| `--worktree [name]`, `-w [name]` | Work in the git worktree `.prism/worktrees/<name>` of the current repository, on branch `worktree-<name>`. `prism` creates it from `origin/HEAD` (or the current commit when `origin/HEAD` is not set) when it does not exist, on a branch with no upstream, and picks a name when you give none. A worktree whose directory you deleted is created again on its branch. A new worktree gets a copy of each gitignored file that a `.worktreeinclude` file at the repository root names, in `.gitignore` syntax. When you exit, a worktree that this session created is removed with its branch when it has no changes, and for one with changes `prism` asks first. A worktree that already existed, one another open `prism` session also uses, or one the agent is still working in, is kept. Not with `--resume`, with an agent that keeps [one conversation](web-ui.md#one-conversation), or with an agent on another machine. |
| `--version`, `-v` | Print the version and exit. |
| `--help`, `-h` | Print help and exit. |

## Connecting to the runtime

`prism` talks to a `prism-server` over HTTP and a WebSocket. By default it uses
`http://localhost:3003`. Override it with:

- the `PRISM_HTTP_URL` environment variable, or
- the `httpUrl` key in `~/.prism/settings.json`.

There's no authentication for the bundled single-agent runtime — the TUI talks
to it directly on localhost.

## Slash commands

Type `/` in the chat input to open the command popup; filter by typing, **Tab**
or **Enter** to complete the selection, then **Enter** to run.

| Command | Arguments | Description |
|---------|-----------|-------------|
| `/help` | — | List all commands. |
| `/copy` | — | Copy the most recent message to the clipboard. |
| `/attach` | `<path>` | Stage a file (≤10 MB) to send with the next message. Offers path completion. |
| `/detach` | — | Remove all staged attachments. |
| `/save` | `[dir\|file]` | Save files shared by the agent's most recent message to disk (current dir by default). |
| `/rename` | `<name>` | Rename the agent (up to 64 characters of letters, digits, spaces and `- ' . &`). |
| `/model` | `<id>` \| `reset` | Set the agent's model, or reset to the server default. |
| `/heartbeat-model` | `<id>` \| `reset` | Set the heartbeat model, or `reset` to inherit the main model. |
| `/task-model` | `<id>` \| `reset` | Set the task model, or `reset` to inherit the main model. |
| `/model-mode` | none \| `auto` \| `fixed` | Show the model mode, or switch between Auto and Fixed; the Auto models are set on the Profile page. |
| `/heartbeat` | `status` \| `start` \| `stop` \| `trigger` \| `every <N>m`\|`<N>h` | Control the heartbeat (interval 1 min – 7 days). |
| `/goal` | `<objective>` \| `status` \| `list` \| `pause` \| `resume` \| `stop` | Set or manage a background goal the agent pursues across turns. |
| `/skills` | `[list]` \| `run <name>` | List installed [skills](skills.md), or run one. |
| `/plugins` | — | List installed [plugins](plugins.md) and what each contributes. |
| `/extensions` | — | Open the [extensions](extensions.md) panel. Enabled extensions' commands appear in the popup too. |
| `/compact` | — | Summarize older history to free up context ([compaction](compaction.md)). |
| `/update` | — | Check for a newer Prism release and install it (native installs only). |
| `/tasks` | — | Open the tasks panel. |
| `/webhooks` | — | Open the webhooks panel. |
| `/config` | — | Open the identity/config viewer panel. |
| `/agent-guide` | — | Edit the agent guide in `$EDITOR` (the agent cannot write it). |
| `/theme` | — | Choose the colour theme, with a live preview ([themes](#themes)). |
| `/exit` | — | Shut down the TUI. |

## Keyboard shortcuts

### Chat

| Key | Action |
|-----|--------|
| `Enter` | Send the message (or run the slash command). While the command popup is open, Enter completes the selection instead of sending. Works while the agent is responding — the message is handed to the running turn. |
| `Shift+Enter`, `Option+Enter`, `Ctrl+J` | Start a new line in the input. Where the terminal sends Shift+Enter as a plain Enter, use `Ctrl+J`. |
| `Esc` | Cancel the in-flight response while the agent is thinking. Leaves what you have typed alone. |
| `Ctrl+O` | Expand the thinking and tool calls in the latest agent message that has any. When it has no tool calls, press again for the latest tool calls. Press again to collapse. |
| `Up` / `Down` | Move one row up or down in the input. On the first row, Up goes back through your message history; on the last row, Down goes forward. Down past the newest message brings back what you were typing. |
| `Home` / `End`, `Ctrl+A` / `Ctrl+E` | Move to the start or end of the line. `Cmd+Left` / `Cmd+Right` do the same in a terminal that passes them to the program. |
| `Option+Left` / `Option+Right`, `Meta+B` / `Meta+F`, `Ctrl+Left` / `Ctrl+Right` | Move one word back or forward. |
| `Ctrl+V` | Stage the image on the clipboard for the next message. |
| `Ctrl+C` | Quit. |

### Command popup (while typing `/…`)

| Key | Action |
|-----|--------|
| `Up` / `Down` | Move the selection. |
| `Tab` | Complete the selected command or path. |
| `Enter` | Complete the selected command, the same as `Tab`. Press Enter again to run it. In the `/attach` path popup Enter sends instead — complete a path with `Tab`. |

### Resume picker (`--resume`)

| Key | Action |
|-----|--------|
| `Up` / `Down` | Move between threads. |
| `Enter` | Resume the selected thread. |
| `Esc` | Cancel and exit. |

### Tasks panel (`/tasks`)

| Key | Action |
|-----|--------|
| `Up` / `Down` | Navigate the list. |
| `n` | Create a new task. |
| `e` | Edit the selected task. |
| `w` | Show the workflow of the selected task, when it has one. |
| `p` | Pause or resume the selected task. |
| `d` | Delete the selected task (`y` to confirm). |
| `Tab` / arrows | Move between fields in the form. |
| `Enter` | Submit the form. |
| `Esc` | Close the panel / cancel. |

### Webhooks panel (`/webhooks`)

| Key | Action |
|-----|--------|
| `Up` / `Down` | Navigate the list. |
| `Space` | Pause or resume the selected subscription. |
| `Enter` | Edit the selected subscription; in the form, save it. |
| `Tab` / arrows | Move between fields in the form. |
| `Left` / `Right` | Change **May post to**. |
| `Space` (form) | Toggle **Deliver only** or a Slack channel, or open the prompt in `$EDITOR`. |
| `Esc` | Close the panel / cancel. |

### Config panel (`/config`)

| Key | Action |
|-----|--------|
| `Tab` / `←` `→` | Move between the file list and the content pane. |
| `Up` / `Down` | Select a document / scroll content. |
| `Page Up` / `Page Down` | Page through content. |
| `Esc` | Close the panel. |

### Theme picker (`/theme`)

| Key | Action |
|-----|--------|
| `Up` / `Down`, `Page Up` / `Page Down`, `Home` / `End` | Move the highlight; the screen shows the highlighted theme. |
| `Enter` | Keep the highlighted theme, or open the editor on **New custom theme…**. |
| `l` / `d` | Make the highlighted theme Auto's light or dark theme. |
| `e` | Edit the highlighted custom theme. |
| `Esc` | Close the picker and go back to the theme you had. |

In the custom theme editor, `Up` / `Down` move between the rows, `Left` / `Right`
change the base theme, `Enter` saves and `Esc` goes back to the picker.

## Settings file

`~/.prism/settings.json` configures the TUI and the [Mac app](mac-app.md). All keys are optional; missing keys
fall back to defaults, and a malformed file is ignored.

```json
{
  "agentName": "Prism",
  "modelId": "global.anthropic.claude-opus-5-5",
  "heartbeatModelId": "global.anthropic.claude-haiku-5-5",
  "cronModelId": "global.anthropic.claude-sonnet-4-6",
  "httpUrl": "http://localhost:3003",
  "hideCursor": false,
  "hideStatusBar": false,
  "theme": "auto",
  "lightTheme": "light",
  "darkTheme": "dark"
}
```

| Key | Purpose | Default |
|-----|---------|---------|
| `agentName` | Display name in the header and chat | `Prism` |
| `modelId` | Model label shown in the status bar *until the runtime reports the model it actually ran*, which then takes over; also seeds the main model when the runtime first bootstraps an agent | runtime default |
| `heartbeatModelId` | Seeds the heartbeat model when the runtime first bootstraps an agent | unset (inherits main model) |
| `cronModelId` | Seeds the task model when the runtime first bootstraps an agent | unset (inherits main model) |
| `httpUrl` | Runtime base URL | `http://localhost:3003` |
| `hideCursor` | Hide the input cursor (accessibility) | `false` |
| `hideStatusBar` | Hide the bottom status bar (accessibility) | `false` |
| `theme` | The colour theme: `auto`, a theme name from [Themes](#themes), or `custom:<name>` for `~/.prism/themes/<name>.json` | `auto` |
| `lightTheme` | The theme `auto` shows on a light terminal | `light` |
| `darkTheme` | The theme `auto` shows on a dark terminal | `dark` |

`PRISM_HTTP_URL` overrides `httpUrl` when set. A terminal that resumes `prism`
after a restart does so only when `PRISM_HTTP_URL` is unset or names the same
address as `httpUrl`. The runtime
(sharing `~/.prism/`) reads `modelId`, `heartbeatModelId`, and `cronModelId`
from this file only when it **first creates an agent** — see
[Configuration → Bootstrap model defaults](configuration.md#bootstrap-model-defaults-prismsettingsjson).

### Mac app settings

The Mac app reads `httpUrl`, `lightTheme` and `darkTheme` from the keys above, and keeps its
own choices under `mac`. An edit of the file shows in the app at once.

```json
{
  "httpUrl": "http://localhost:3003",
  "mac": {
    "darkTheme": "tokyo-night",
    "density": "compact",
    "shortcuts": { "new-window": "" }
  }
}
```

| Keys under `mac` | Values, with the default first |
|-----|---------|
| `appearance` | `auto`, `light`, `dark` |
| `lightTheme`, `darkTheme` | A theme name, or `custom:<name>`. Default: the shared key of the same name |
| `interfaceStyle` | `glass`, `solid` |
| `tintInterface`, `swipeSidebar` | `true`, `false` |
| `windowTransparency` | `0` to `0.6` |
| `backgroundBlur`, `controlJK` | `false`, `true` |
| `inactiveWindow` | `system`, `unchanged` |
| `density` | `comfortable`, `compact` |
| `conversationWidth` | `normal`, `narrow`, `full` |
| `toolbar` | `always`, `hover`, `hidden` |
| `sidebarTextSize` | Points. `0` follows the Mac |
| `animation` | `snappy`, `natural`, `off` |
| `messageFont`, `codeFont` | A font family. Default: the system's |
| `messageSize`, `lineHeight`, `codeSize` | `14`, `1.32`, `12.5` |
| `ligatures` | `true`, `false` |
| `copyOnSelect` | `false`, `true` |
| `appLinks` | `ask`, `always`, `never`, for a link that opens another app |
| `trustedLinks` | The kinds of link that open without a question |
| `quickAskShortcut` | A shortcut, such as `opt+space`. Default: none |
| `quickAskClosesOnBlur`, `hideInScreenSharing` | `true`, `false` |
| `quickAskDisplay` | `pointer`, `activeWindow`, `menuBar` |
| `quickAskPosition` | `center`, `top`, `bottom`, `left`, `right` |
| `quickAskWidth`, `quickAskHeight` | `640`, `460` |
| `notifyReply`, `notifyQuestion`, `notifyFailure`, `notifyScheduled` | `true`, `false` |
| `dockBadge`, `sounds` | `true`, `false` |
| `soundVolume` | `0.6`. From `0` to `1` |
| `showWindowAtLaunch`, `checkForUpdates`, `downloadUpdates` | `true`, `false` |
| `presence` | `both`, `dock`, `menuBar` |
| `defaultFolder` | The folder that new conversations start in. Default: none |
| `staysOutOfApplications` | `false`, `true`. `true` stops the offer to move to Applications |
| `shortcuts` | A shortcut for each command that you changed. An empty one removes it |
| `sendWith` | `return`, `commandReturn` |
| `microphone`, `speaker` | A device's id. Default: the Mac's |

## Themes

Use these names for `theme`, `lightTheme`, `darkTheme` and a custom theme's `base`.

| Theme | Name | Palette |
|-------|------|---------|
| Terminal (native shell colours) | `terminal` | Your terminal's own colours |
| Dark mode / Light mode | `dark` / `light` | Prism |
| Dark / Light mode (colour-blind friendly) | `dark-colorblind` / `light-colorblind` | Prism, with blue and orange for success and failure |
| Dark / Light mode (ANSI colours only) | `dark-ansi` / `light-ansi` | Your terminal's 16 colours |
| Tokyo Night / Tokyo Night Day | `tokyo-night` / `tokyo-night-day` | [tokyonight.nvim](https://github.com/folke/tokyonight.nvim) |
| Solarized Dark / Solarized Light | `solarized-dark` / `solarized-light` | [Solarized](https://github.com/altercation/solarized) |
| Apprentice / Apprentice Light | `apprentice` / `apprentice-light` | [Apprentice](https://github.com/romainl/Apprentice) |
| Catppuccin Mocha / Catppuccin Latte | `catppuccin-mocha` / `catppuccin-latte` | [Catppuccin](https://github.com/catppuccin/catppuccin) |
| Tomorrow Night / Tomorrow | `tomorrow-night` / `tomorrow` | [Tomorrow Theme](https://github.com/chriskempson/tomorrow-theme) |
| seoul256 Dark / seoul256 Light | `seoul256-dark` / `seoul256-light` | [seoul256.vim](https://github.com/junegunn/seoul256.vim) |
| Posterpole / Posterpole Light | `posterpole` / `posterpole-light` | [posterpole.nvim](https://github.com/ilof2/posterpole.nvim) |
| Dracula / Alucard (Dracula light) | `dracula` / `alucard` | [Dracula](https://draculatheme.com) |

A custom theme in `~/.prism/themes/<name>.json` holds `name`, `base` (default
`dark`) and `overrides`. Each override sets one colour: `accent`, `other`, `ok`,
`err`, `warn`, `info`, `code`, `dim`, `faint`, or the backgrounds `band` (your
messages), `card` and `selected`. A colour is `#rrggbb`, `#rgb`, `ansi256(n)` or
`ansi:<name>`, one of the 16 terminal colours such as `ansi:red` or
`ansi:cyanBright`. The TUI skips an unknown name or value and uses the rest of the
file, and names a file it cannot read in the conversation.
