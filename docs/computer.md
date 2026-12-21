# The agent's computer

Prism has its own desktop and browser. Ask it to use websites or desktop apps in chat, goals, or scheduled tasks. Press the monitor at the top right of the chat in the [Web UI](web-ui.md) at any time to watch it work. Prism [reads a public page](tools.md#reading-web-pages) without the browser, so ask it to use its computer when you want to watch it read.

When Prism can identify the active browser tab on its own desktop after a click, you can ask what the page said later in the same chat.

In the same chat, ask Prism to check a recent screenshot again, even after it summarizes the conversation.

## What you need

Run the published container image, which includes the desktop packages. Signed-in browser sessions are saved in the persistent data volume.

## Watching and taking control

While Prism uses a computer in a chat, a card in the conversation shows its screen live. Press the card, or the monitor at the top right of the chat, to see the whole screen beside the chat. While the computer is beside the chat, the card says so. While a help request has that place, the card waits for it to close. Drag the computer's left edge to make it wider. The chat keeps room for itself. A window too narrow for both shows the computer over the whole window.

Beside the chat, click the screen to take the mouse and keyboard, and press Esc to hand them back. Paste types into the focused field. The status under the screen shows who has control and how many runs wait for the computer, and **Open conversation** goes to the conversation using it. **Stop** ends Prism's task, and **Return control** gives a paused computer back to Prism. Desktop sound starts off there; use **Sound** to hear it. Closing the panel while you have control hands the computer back to Prism.

While you have control, ask Prism to inspect the screen if you need guidance.

The panel lists the help requests waiting on that computer. **Open conversation** goes to the web conversation a request came from. **Help** opens every other request beside the chat: one of this conversation, one from Slack or Teams, and one with no conversation. A sign-in opens there too, with its form and the desktop, for a step the form cannot finish.

## Showing Prism your own screen

During a call from the chat, the share button in the call bar shows Prism your own screen,
window or tab, the way you would in a video call. Ask it to look and it reads what is there.
While you answer a help request at the keyboard, Prism sees none of your screen. Sharing and
recording need Prism's own computer and a browser that can share a screen, which most phone
browsers cannot.

The record button captures that screen while you talk through what you are doing, for something
that takes more than a glance. Press stop and Prism is given the whole thing — your screen
as it changed, and your voice over it — and answers about it. Sharing stops with the
recording. It cannot hear you while a recording runs, so it will not interrupt, and a
recording stops itself after five minutes.

## When Prism needs help

When a website asks only for a username and a password, the request comes with a box for them: in the chat and in the terminal UI. Check the website shown above the fields, fill them in, and press **Sign in**.

When Prism needs help, the live desktop opens in a resizable panel on the right side of chat. Close it with the X to hand back control, then reopen it from the request in chat; use fullscreen for more room. Click the desktop, finish the step, and press Esc or **I’m done** to resume the request. The chat shows a completed or dismissed status where the request appeared.

From Slack, **Open Computer** opens the request in the Web UI, with the screen beside the chat. A request from a web conversation opens in that conversation, and any other opens beside the latest one.

When Prism asks for help in a conversation and has a notification tool, such as one its host provides, it sends you a notification.

A request from a conversation, or from a goal started in one, appears in that conversation. A request from a heartbeat, a webhook, or a scheduled task that is not tied to a conversation goes to the chat and to Slack, and you can answer it in either. Later runs use the same request while it waits. A heartbeat, a webhook or a scheduled task waits up to 30 minutes for your answer and then continues where it stopped; without an answer, it finishes without that step.

While you are completing a help request, Prism's inference is paused, so it cannot see what you type. After the help request ends, any password fields are cleared. Type the password on the desktop, never in a chat message, and submit the sign-in before you press Esc or **I’m done**. The browser never offers to save a password.

A blocked website can wait while Prism works elsewhere. When you hand back control, the interrupted turn finishes first; the request you unblocked follows it. **Dismiss** closes a help request; Prism treats it as dismissed in later conversation turns. **Stop** cancels the invocation using the computer.

## Several requests

Computer requests take turns. A conversation waiting for the desktop shows **Waiting for the computer** and offers **Stop**. Other requests can continue using connectors or shell tools. Prism handles desktop steps in the main conversation and can delegate other work to subagents.

In a call started from the chat, Prism uses its computer as in a typed turn, and the card shows it. Pressing **Stop** ends the computer task, not the call. A help request from the call appears in the conversation, and the call hears your answer. Voice can discuss the screen and pass instructions to an active chat task. What is said in a call is kept in the conversation it continues, as [voice chat](voice-chat.md) describes.

## Remote computers

Prism can also use a computer of yours, such as your laptop. A computer appears in the computer panel beside the chat once its computer client adds it, with whether it is connected now. With more than one computer, the panel lists them: select one to watch it or take control, rename it, or remove it, which disconnects it at once.

Ask Prism to use a computer by its name. When Prism has no computer of its own and you have connected one, it uses that one. Only conversations and goals use your computers; heartbeats, scheduled tasks and webhooks use Prism's own computer.

On your computer, Prism uses the browser through the desktop, and the help requests ask you to take control rather than for a password. Sound, voice chat, screen sharing and recording are on Prism's own computer only. When you take over at the computer itself, Prism waits until you give it back.

To write a computer client of your own, see the [computer link protocol](computer-link-protocol.md).

## Links from Slack

Mirantis Agent Platform deployments supply the public address automatically through `NEXUS_INGRESS_ORIGINS_WEB` (or the name of the exposed Web UI port). Set `PRISM_PUBLIC_URL` for standalone deployments or to override that address, including any path prefix.

## Troubleshooting

- **The monitor button is missing from the chat.** Run the published container image with its desktop packages, or connect a computer of yours.
- **Your computer shows Not connected.** Start its computer client, and check that the computer can reach Prism's address.
- **Your computer shows Screen not shared.** Allow its computer client to record the screen in the computer's settings.
- **The viewer reconnects.** Wait for the live stream, then take control again if needed.
- **The tab needing help has closed.** Use the current desktop or tell Prism to reopen the website.
- **The runtime restarted.** Ask Prism to continue the interrupted request. Browser logins stored in the data volume remain available.
