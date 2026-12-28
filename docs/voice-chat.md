# Voice chat

You can talk to the agent out loud: your client sends your microphone, the agent
answers, and its tools run while you speak. Where
[voice meetings](voice-meetings.md) put the agent in a Google Meet call, a voice
chat is a direct conversation between the agent and one client.

**A call continues the conversation you start it from.** The agent hears the
recent messages of that conversation, so you can pick up where you left off. In
[one-conversation mode](web-ui.md#one-conversation) that is always the one conversation.

**What is said is kept in that conversation, as it is said.** Your words and the
agent's replies appear as messages, with its tool work shown as in a typed turn,
and an interrupted reply keeps the words you heard. Your spoken words are stored
under your name, as a typed message is. The agent answers a message typed during
the call by voice, and names the sender when someone else typed it. A message from
another agent or a finished task gets its answer in a typed turn after the call. A
goal the agent starts during the call begins its work once the call ends. A call
started while the agent still works adds its words to the conversation once that work
ends, or when the call ends.

A voice service from an extension stores only the messages you type: the agent
answers each with a text turn. To speak a message into the thread instead, use
[dictation](dictation.md).

## What you need

A Realtime credential, from managed OpenAI/Azure or `OPENAI_REALTIME_API_KEY` /
`OPENAI_API_KEY` in a standalone direct setup (no managed inference variables
or custom `OPENAI_BASE_URL`), shared with voice meetings — see
[Configuration](configuration.md#voice-chat).

The default voice service, GPT-Live, connects to the voice endpoint with its final
`/realtime` replaced by `/live/sessions`. An endpoint that serves only `/realtime` needs
`REALTIME_PROVIDER=openai-realtime`.

If outbound traffic is filtered, allow the resolved voice endpoint: Mirantis Agent Platform for
managed voice, or `api.openai.com` for direct voice.

Nothing else. The audio travels on the connection your client already uses for
chat, so a voice chat works wherever chat works: a container, a hosted sandbox
behind a reverse proxy, the installed binary. A voice meeting needs Chromium and
PulseAudio; this needs neither.

The agent has one voice, so **one call at a time**. A voice chat is refused while
a Meet call is live, and a Meet call is refused while a voice chat is live.

## Starting a call

Press the phone at the top right of the [Web UI](web-ui.md#chat)'s chat page; the
browser asks for the microphone the first time. A call and a
[voice message](dictation.md) cannot run at the same time.

The terminal UI has no voice control. Another client starts a call by speaking
the runtime's voice frames on the chat connection —
`backend/src/services/voice/socket_audio.rs` and
`backend/src/services/websocket_gateway_service.rs` define them. A client that
sends pictures of its user's screen sets `userScreen: true` in `voice_start`.
Only such a call lets the agent see that screen and receive recordings of it.

The agent speaks the language you speak, and switches when you do.

## The agent's voice

By default the voice follows the agent's name, in a voice chat and in a
[meeting](voice-meetings.md). A name most people read as a man's gets `cedar`,
and any other name gets `marin`. After the agent renames itself, its next call
speaks with the new name's voice. A call that starts before the name has been
read speaks with `marin`.

To give every call one voice, set `OPENAI_REALTIME_VOICE`, for example to
`marin`.

## The agent's computer

In a call started from the chat, the agent uses its computer when you ask, as in
a typed turn; **[The agent's computer](computer.md)** describes the card, **Stop**
and help requests, and how to share or record your own screen in the call. Voice
can pass your instructions to an active chat task.

With the default provider, a long call can run out of room for pictures of the
screen and then for requests. The agent tells you, and a new call starts with room again.

In a call started from the chat, asking the agent to connect Claude or Codex
posts the sign-in card in the conversation, as in a typed turn.

## Who the agent answers

A voice chat is either a conversation or a room, and the client says which when
the call starts. Changing it means ending the call and starting another.

With the default provider, `openai-live`, the GPT-Live model decides for itself when to
speak, in a conversation and in a room alike. The rules below apply with
`REALTIME_PROVIDER=openai-realtime`.

**A conversation** is the default: one person is talking to the agent, so
everything the microphone hears is meant for it, and the agent answers each
utterance as soon as you stop speaking. This is a phone held to your ear.

**A room** is several people talking, most of it to each other. The agent listens
to all of it and answers only the utterances aimed at it, so somebody has to call
it by name. A name that is mentioned rather than used — "I asked Prism about that
yesterday" — does not summon it, and a follow-up inside an exchange it is already
part of reaches it without the name being repeated. Expect two things: the agent
stays quiet for long stretches, which is it working, and each answer starts about
a second later than in a conversation.

## A group's call

A [group chat](groups.md#voice-calls) has calls of its own, with several people and several
agents. A call server connects each agent to it. The agent acts for every person who is
signed in to the call, and what is said becomes messages of the group.

## What it can do, and its authority

The agent brings the tools it has in a call: its shell, its memory, its
configuration, and whatever else the runtime gives it. Two tools are withheld.
**File sharing** stores a file and hands back a reference for the chat machinery
to deliver, which a call does not run, so it would file something away that
reached nobody. **Sending messages** posts to a channel, and a call keeps no
record of what it sent. Ask the agent for the file or the channel message in chat
afterwards.

**A call is not an authenticated channel.** The runtime does not authenticate a
voice chat any more than it authenticates its other endpoints: auth is terminated
by the platform routing in front of the container. Whoever reaches that
connection can speak, and the agent cannot verify who they are.

Nothing else is held back. The single guardrail is an instruction in the
agent's prompt: announce what it is about to do and get an explicit "yes" before
anything that deletes, deploys, spends money, grants access, or changes its own
configuration. **That includes changing itself** — renaming itself, rewriting its
Soul, user profile, memory, vision or heartbeat config, and changing its
settings. So a sentence agreed in a call can change the agent for every future
turn on every channel, not just for the length of the call.

Instructions are a strong default, not enforcement. Treat access to a voice chat
as handing over the agent's own authority, its own configuration included. Waiting
to be addressed, with `openai-realtime`, narrows what the agent *responds* to, not
what it can be asked to do. For a real restriction, start the agent with a narrower tool surface.

## When it doesn't work

- **The call is refused.** The text says why: a Meet call holds the agent's
  voice, another client already has the session, or the runtime is still loading
  its agent and the call can be retried.
- **The call ends on its own.** The agent's model session closed. Start another.
- **The agent talks over you, or answers nothing.** Both are the client's audio
  handling: it has to send your microphone continuously, silence included, since
  the silence is how the end of an utterance is found, and it has to drop
  unplayed audio when the runtime tells it to.
- **Speech sounds broken on a mobile link.** The audio rides the chat connection,
  which has no jitter buffer and no packet-loss concealment, so a poor link sounds
  worse here than a media transport would.
