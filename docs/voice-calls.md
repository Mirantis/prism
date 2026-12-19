# Voice calls

Prism can take part by voice in a call that runs on [its computer](computer.md): a web
meeting in its browser, or a call app installed on its desktop. Ask it in chat:

> Join the call at `https://meet.example.com/abc-defg-hij` and take part by voice.

The agent opens the call with its computer, turns its camera off, joins, and connects its
voice. Open **Computer** in the [Web UI](web-ui.md) to watch it. Only a person in chat can
ask the agent into a call. A scheduled task, a heartbeat or a webhook cannot.

The agent has one voice, so a call, a [voice chat](voice-chat.md) and a
[voice meeting](voice-meetings.md) exclude each other.

## What you need

1. **The agent's computer**, which the published container image includes.
2. **A voice credential**, the same one voice chat uses. See
   [Configuration](configuration.md#voice-chat).
3. **A signed-in call app, when the app needs an account.** Take control on the
   Computer page and sign in once yourself. Other people in the call see that account's
   name, so use a dedicated one.

Each call app carries its audio its own way: some over UDP, others over a WebSocket. If
your deployment filters outbound traffic, allow what your call app documents, or the
agent joins and hears nothing.

## In the call

The agent speaks through the desktop's microphone, **Built-in Audio Analog Stereo**.
After it joins, it says whether the call app is using that microphone. If it is not,
nobody hears the agent: ask it to unmute, or choose that microphone in the app yourself.

- **It hears the call as one stream**, and every sound the desktop plays, a video in
  another tab included. It is not told who is speaking, so it asks when a name matters,
  and it reads important details back before it acts on them.
- **In a group it answers when it is spoken to.** Say its name, or ask it a direct
  question. With other agents in the call, address each one by name. With
  `REALTIME_PROVIDER=openai-realtime` the agent answers when it is named, and a follow-up
  to its own last answer, and stays quiet otherwise. With the default provider it decides
  for itself, so two agents can still both answer.
- **With the default provider, its voice hands each request to the agent**, which works
  on its chat model with its tools while the voice keeps talking. Requests run one at a
  time, in the order you make them.
- **It uses the call app's own controls** through its computer: mute, camera, chat,
  screen sharing and the leave button. A screen share shows the whole desktop, so the
  agent stops sharing before it asks you for help. Stop the share yourself before you
  take control on the Computer page.

## What it can do, and what it asks first

The agent has its tools in a call except file sharing, sending messages, goals and the
meeting tools. It does not search your conversations from a call. When a website needs
you, it sends a [help request](computer.md#when-prism-needs-help) to the Computer page,
and only the call can continue its own requests. Work that needs more time becomes a
one-off [scheduled task](scheduled-tasks.md) whose result arrives in your chat.

**A call is not an authenticated channel.** Anyone in the call can speak, and the agent
cannot verify who they are. The only guardrail is an instruction to get an explicit
spoken "yes" before anything that deletes, deploys, spends money, grants access or
changes its own configuration, and anyone in the call can give that "yes". Treat a call
as handing the agent's authority to everyone in it.

## When the call ends

Ask the agent to leave: it presses the app's leave button and disconnects its voice.
The voice also ends by itself when:

- the call app has released the microphone for about two minutes, whatever else the
  desktop still plays;
- no app has used the microphone for 15 minutes since it joined;
- the call reaches `MEETING_TIMEOUT_MINUTES` (60 by default);
- the voice connection or the computer's audio is lost;
- you press **Stop** while the agent is still joining.

## Privacy

By default Prism keeps no recording and no transcript of a call, and what is said in the
call never becomes a message in your conversation. It keeps:

- the chat turn that asked the agent to join, including which app took its microphone;
- the cost of the call's voice and of its requests, on the [Spending](spending.md) page;
- what the agent does with its tools, as from chat: a memory it saves, a scheduled task
  it creates and that task's result in your chat, a file it writes, and a help request on
  the Computer page until the call ends;
- LLM traces with no prompts or answers, and logs with no words said in the call unless
  `MEETING_TRANSCRIPT_LOGGING=full`, as for
  [voice meetings](voice-meetings.md#what-ends-up-in-the-log).

Where the call goes depends on the provider:

- **Default provider:** the call's audio goes to the voice provider. For each request the
  voice hands over, the agent's chat model receives what was said in the call up to that
  request and the agent's earlier answers in this call.
- **`REALTIME_PROVIDER=openai-realtime`:** the call's audio goes to the voice provider,
  and the voice uses the agent's tools itself.

The agent does not bring its memories into a call on its own: it searches them only when
it chooses to, and anyone in the call can ask it to.

Tell the other participants that the agent is in the call and what it is for.

## When it doesn't work

- **The agent does not offer to join.** The runtime has no computer or no voice
  credential.
- **Nobody hears the agent.** The call app is muted or uses another microphone.
- **The agent hears nothing.** The other participants are muted, or the app plays
  through a device other than the desktop's default speaker.
- **The voice left mid-call.** The voice connection or the computer's audio was lost.
  Ask the agent to connect its voice again.
