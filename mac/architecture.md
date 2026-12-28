# Mac app architecture

Prism for Mac is a native client of the runtime. The runtime has the behavior and the data. The
app draws them, and adds what a Mac app can do and a browser tab cannot.

## Principles

1. **The main thread draws and places rows.** Network, decoding and Markdown run off it. It waits for one layout pass,
   which runs on every core, when rows change and when the window gets another width.
2. **Speed comes before memory.** Recent conversations stay ready. Every cache still has a limit.
3. **An idle app does almost nothing.** No animation runs. While a window shows, the app reads the agent's
   state every 30 seconds. A covered app has only the socket's ping.
4. **Every action is a command.** A menu, a shortcut, the palette and a test all run the same one.
5. **A limit is a test.** Each number under [Limits](#limits) fails CI when it is exceeded.
6. **Development never disturbs a person.** A development build runs in the background unless it is
   started with `--show`.

## Stack

| Part | Choice |
|---|---|
| Language | Swift 6, strict concurrency |
| Screens | SwiftUI |
| Transcript | Core Text in a custom `NSScrollView` |
| Composer | `NSTextView` |
| Minimum system | macOS 26 on Apple silicon |
| Network | `URLSession` for REST and the sockets, `Codable` wire types |
| Local state | One small SQLite file for each runtime, through the system's `libsqlite3` |
| Voice and dictation | `AVAudioEngine`, PCM16 on the chat socket |
| Computer screen | `AVSampleBufferDisplayLayer` shows the H.264 stream |
| Charts | Core Graphics and Core Text |
| File previews | Quick Look |
| Updates | Sparkle 2, the one third-party dependency |
| Project | One SwiftPM package, and a small Xcode project for the bundle, icon and entitlements |

The app contains no web view.

## Modules

A module imports only modules below it.

| Module | Holds |
|---|---|
| `PrismApp` | Windows, screens, menus, the command table, settings, the updater |
| `PrismTranscript` | The conversation view: rows, selection, scrolling, VoiceOver |
| `PrismGeneratedUI` | Native charts and buttons for the agent's `show_ui` and for extension pages |
| `PrismComputer` | The screen stream of a computer and its input |
| `PrismVoice` | Calls and dictation |
| `PrismUI` | Themes and shared controls |
| `PrismChat` | Conversations, outbox, drafts, slash commands, the copy on disk |
| `PrismText` | Markdown to blocks, code colouring, text layout |
| `PrismRuntime` | REST client, chat socket v2 client, wire types |

`PrismBench` measures the transcript's scroll speed.

## Conversations

- `ChatSocket` has the cursor. It resumes after a lost connection, and the app loads history again when
  `welcome` says `resumed: false`.
- An unsent message is in the SQLite file, so it survives a quit and goes out again under the same id.
  Drafts and reading positions are there too.
- The file also has a copy of recent conversations. The app shows it at launch, before the runtime
  answers. History stays in the runtime.
- **A new conversation is made in the runtime at once**, before its first message. The window is empty
  and ready while the runtime answers, and typed words move into the conversation. An empty newest
  conversation is used again.

## Transcript

The runtime delivers whole messages, so a message is laid out once per width.

- The document draws in strips of 256 points. A scroll moves finished strips and draws at most the next
  one.
- Text, tables, code and tool calls are Core Text. A chart, an image, a question card or a sign-in card
  is a native view in the row, made when it comes near the screen.
- A conversation opens with its newest 50 messages, and scrolling up loads more. It holds the newest 5,000.
- `ChartDrawing` draws a chart in 5–12 ms, which fits in the time before its row shows. The axes follow the
  web UI's rule.
- Selection runs across messages. Copy gives Markdown and rich text.
- Each row is an accessibility element with its text, links and buttons.

## Limits

On an M3 Pro, in a release build.

| What | Limit | Measured |
|---|---|---|
| Launch to a usable composer | 250 ms | 222–250 ms on a quiet Mac, up to 300 ms on a busy one |
| Main thread per scroll frame, p99 | 8.3 ms, one frame at 120 Hz | 6.3–7.4 ms with 1,000 messages, 6.4–6.8 ms with 5,000, 7.2 ms with 500 charts |
| Memory with a conversation open | 200 MB | 51 MB, and 177–179 MB after 75 long turns. 307 MB when a person has scrolled back through 5,000 messages |
| Processor time when idle | under 0.1% | 0.02%, and 0.006% with the window covered |
| Download | 15 MB | 4.4 MB |

`npm run test:speed:mac --workspace=prism-agent-e2e` checks launch, memory, idle time and download.
`swift run -c release PrismBench scroll [messages] [charts]` in `mac/` measures the scroll. CI allows four times as long for a
launch, because its machines are slower.

## Settings

- The app shares `~/.prism/settings.json` with the terminal UI. It writes `httpUrl` and its own keys
  under `mac`, and keeps the rest of the file as it is.
- `Settings.swift` is the one list of settings, each with its default.
- Both clients take their palettes from `cli/src/theming/themes.json`.

## The app and the runtime

- The app runs no agent. `prism-server` stays the background service that the installer registers.
- With the default address and no runtime, the app offers to install one with the bundled `install.sh`.
- An extension runs in the runtime. The app shows its commands and pages. An install turns it on with the
  access it declares, and turning it on again shows that access first.

## Install and update

- The app is a package of its own in the same GitHub release, under the same version:
  `prism-<version>-mac-app.zip` and `.dmg`. `install-mac.sh` installs the zip.
- **App.** Sparkle checks daily, downloads the difference in the background and installs it at the next
  quit, or at once on request. An EdDSA key signs each archive, and the app refuses one that does not
  match.
- **Runtime.** The app shows the state from the `update` event and calls `POST /agents/update`.
- One notice covers both, and one press starts both. The two update in any order: CI also tests the app
  against the latest released runtime.
- `release-production.yml` builds the app when the repository has the variable `MAC_UPDATE_PUBLIC_KEY`. The
  `production` environment has the secret `MAC_UPDATE_PRIVATE_KEY`, so only an approved release can sign an
  update. Sparkle's `generate_keys` makes the pair.

## Development

```bash
cd mac
swift build && swift test
.build/debug/PrismDev          # in the background
.build/debug/PrismDev --show   # with a window
```

A background run has no window on a display, no Dock icon, menu bar item, sound, notification, global
shortcut or permission prompt. It has its own data and clipboard, and reads the shared settings file
without writing it. These variables work in a debug or automation build:

| Variable | Use |
|---|---|
| `PRISM_AUTOMATION` | The path of a Unix socket that reads the windows as text, presses, types and takes pictures. `AutomationServer.swift` lists its requests. |
| `PRISM_HTTP_URL` | The runtime's address |
| `PRISM_SETTINGS` | Another settings file, which the run may write |
| `PRISM_APP_DATA` | Another data folder |

## Tests

| Layer | Covers | Runs |
|---|---|---|
| `swift test` | Every module. Replays `v2-session.json`, `rest-answers.json` and the cases shared with the web UI. | Any Mac, seconds |
| `e2e/mac/features` | Each feature against a real runtime with a scripted model, in the background | Locally and in CI |
| `e2e/mac/speed` | The limits above | Locally and in CI |
| `mac/UITests` | The menu bar item, the global shortcut and permission prompts | CI |

One view modifier, `.control`, names a control for both the automation socket and XCUITest. A test
waits for a state.

**Staying the same as the other clients.** The backend's tests record each REST answer, and the tests of
all three clients read it. `scripts/check-mac-parity.sh` fails a pull request that changes a screen of the
web UI without a change in `mac/`, unless it has the label `mac-unaffected`.
[`docs/PARITY.md`](docs/PARITY.md) lists what one client has alone.
