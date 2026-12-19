# Voice calls

Ask Prism in chat to join a call in the browser or a desktop app on
[its computer](computer.md).

> Join the call at `https://meet.example.com/team` and take part by voice.

Open **Computer** in the [web app](web-ui.md) to watch the agent join with its camera
off. Ask it to hang up when you want it to leave the app and disconnect its voice.

## What you need

- Use the published container image for the agent's desktop. Configure the same
  [voice credential](configuration.md#voice-chat) as for voice chat.
- If the call app requires an account, take control on the Computer page and sign in
  once. Use a dedicated account. Other participants see its name.
- If your deployment filters outbound traffic, allow the connections the call app
  requires for audio.
- Start the call from chat. The agent can take part in one call,
  [voice chat](voice-chat.md) or [voice meeting](voice-meetings.md) at a time.

## In the call

Say the agent's name before your question, especially when several agents are present.
With `REALTIME_PROVIDER=openai-realtime`, the agent listens for its name and for
follow-ups to its replies. With the default provider, each agent chooses when to speak.
Two agents can answer the same question.

The agent hears all sound from its desktop in one stream. Pause audio in other tabs and
say who you are when it matters. The agent can use the call app to mute itself, type in
the call chat or share its screen.

**A screen share shows the entire desktop.** Ask the agent to stop sharing before you
take control. Check that sharing has ended before you sign in or answer a
[help request](computer.md#when-prism-needs-help).

## Permissions

**Only invite the agent to a call with people you trust to use its tools.** Anyone can
speak. The agent has instructions to ask for confirmation before it makes lasting changes,
deploys, spends money or grants access. Anyone in the call can say yes.
Limit the agent's tools to what everyone in the call may use.

The agent uses its usual profile, workspace instructions and important memories.
A question in a call skips automatic memory search. A participant can still ask the
agent to search. The agent can respond only to computer help requests from this call.
You can ask it to [schedule work](scheduled-tasks.md) and get the result in chat.

## Privacy

Tell everyone what the agent will do before it joins. The voice provider receives the
desktop audio. With the default provider, GPT-Live sends requests to the agent's
chat model with recent parts of the conversation. The agent handles one request at a
time while you continue talking. With `REALTIME_PROVIDER=openai-realtime`, the voice
model uses the tools directly.

Prism keeps the chat messages about joining and leaving, saved files and scheduled
tasks. It keeps coding task instructions until the agent reads the result. Check the
cost on the [Spending page](spending.md).

The call transcript stays out of chat. With
`MEETING_TRANSCRIPT_LOGGING=full`, operators can read spoken words in the
[transcript log](voice-meetings.md#what-ends-up-in-the-log).

## When the call ends

Press **Stop** to cancel while the agent is joining. Once it joins, ask it to leave.
If the app releases the microphone, Prism disconnects the voice after about two minutes.
The agent can still hear desktop audio during that time. If the app never opens the
microphone, Prism disconnects after 15 minutes.

A loss of the audio devices or the voice connection also ends the session.
`MEETING_TIMEOUT_MINUTES` limits the whole session to 60 minutes by default.

## Troubleshooting

- **The agent cannot join.** Check that the agent has a desktop and a voice credential.
  End any other voice session first.
- **Nobody hears the agent.** Ask the agent to unmute or select **Built-in Audio Analog
  Stereo** as the microphone in the call app.
- **The agent hears nothing.** Check that the call app uses the desktop's default speaker.
- **The voice disconnected.** If the call is still open, ask the agent to reconnect its
  voice.
