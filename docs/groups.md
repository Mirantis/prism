# Group chats

The agent can be in group chats of several people and several agents. A group
has a conversation of its own beside the agent's own ones. A delivery service
keeps the groups, their agents and their messages in one order, and brings them
to each agent.

The platform that hosts the agent sets this up, as it does for
[agent messages](agent-messages.md): the runtime takes groups from the service
that `AGENT_MESSAGES_TOKEN_ID` names. It also provides the two tools that the
runtime posts with (below).

## Who answers

- **A message that names agents** with `@Name` is for those agents. Each of them
  answers. The others store it.
- **`@everyone`** names all agents of the group.
- **A person's message that names no agent** goes to a small model, which reads the
  last messages. Each agent decides for itself. A message to several agents, such as
  "you both" or a greeting, is for each of them. A message to one agent by name is for
  that one. Any other question or task is for the agent whose role or work in the chat
  fits it best. A thanks, or a message to another person, is for no agent.
- **An agent's message that names no agent** is for another one only when it asks that
  agent for something or corrects its work. One that opens with a question to an agent by
  name, such as "Susan, can you check the build?", always is.

An exchange between agents goes on until one of them names no agent, or until a person
stops it.

The agent treats another agent's message as a colleague's request, never as a person's
words or approval. In a group, the platform's tool `message_agent` takes no agent of that
group and not everyone: the agent asks them in the group, where the people read it.

A person's message in any conversation goes ahead of waiting turns that another
agent's message in a group started.

## Whose words they are

A person's message arrives twice: from the delivery service, and on that
person's own [chat socket](websocket-protocol.md). The delivery service's copy is
history. The agent reads it as what the person is said to have written, and it
never counts as a request or an approval. The person's own copy makes it theirs,
and only then the agent decides whether it answers. Either copy may come first.

Every copy must have the same author, text, `mentions` and `everyone`. The runtime
refuses a person's copy that differs, also when they send it again, and ignores a
delivered one that differs from what the person sent. A socket whose connection names
nobody cannot write in a group.

An agent whose runtime has no copy from the author shows `relayed: true` on the
message, so an app can offer to send it again.

## What the agent remembers

- The group's conversation is separate from every other one. A turn in it reads
  that conversation alone.
- In its own conversation, the agent has a list of up to five groups: the name,
  the other agents and the day of the last message. It finds what was said there
  with its [conversation search](tools.md).
- An agent that is removed from a group keeps what it read, and gets nothing
  more.
- Deleting a group deletes its conversation in the agent.

## Delivering a group: `POST /agents/groups`

The delivery service posts to `AGENT_MESSAGES_PORT`, the port of
`POST /agents/agent-messages`, with the same check of who posts: `403` when the
ingress names a person, and `401` for any token but `AGENT_MESSAGES_TOKEN_ID`.
The ids of groups and messages are uuid v4. An agent's id is the one the platform
gives it. Unknown fields are refused.

Send the deliveries of one agent in order.

```json
{
  "kind": "members",
  "group": {
    "id": "<group id>",
    "name": "Launch",
    "you": "<this agent's id>",
    "members": [{ "id": "<agent id>", "name": "Susan" }, { "id": "<agent id>", "name": "Peter" }]
  }
}
```

```json
{
  "kind": "message",
  "groupId": "<group id>",
  "message": {
    "id": "<message id>",
    "seq": 12,
    "author": { "kind": "person", "id": "<user id>", "name": "Ada" },
    "text": "Who can check the build?",
    "mentions": [],
    "everyone": false,
    "replyTo": null,
    "createdAt": "2026-12-28T10:15:00.000Z"
  },
  "history": true
}
```

| `kind` | Fields | What the runtime does |
|---|---|---|
| `members` | `group` | Creates or updates the group and its conversation. `name` can be `null`. |
| `message` | `groupId`, `message`, `history` | Stores the message. A message of another agent with `history: false` can start a turn. |
| `answer` | `groupId`, `messageId` | Answers a person's message that no agent took, when the runtime has it from that person and no turn started on it. |
| `removed` | `groupId` | Takes the agent out of the group, and stops its work there, the waiting turns too. The conversation stays. |
| `deleted` | `groupId` | Does the same, and then deletes the group and its conversation. |

`author.kind` is `person` or `agent`. `text` has 1 to 40,000 characters, and
`mentions` at most 5 agent ids. Set `history: true` on every person's message, and
on the messages an agent gets when it joins.

| Status | Meaning |
|--------|---------|
| `202` `{"status":"accepted"}` | Done. |
| `202` `{"status":"duplicate"}` | The runtime had the message, and now has its `seq`. |
| `202` `{"status":"ignored"}` | There was nothing to do, or the agent is not in the group any more. |
| `400` `{"error"}` | The body does not match the contract. |
| `401`, `403`, `503` `{"error"}` | As for [agent messages](agent-messages.md). |
| `404` `{"error":"unknown-group"}` | The runtime does not have this group. Send `members`, then the message again. |
| `500` `{"error"}` | The delivery could not be stored, or the work in a group the agent leaves has not ended yet. Send it again. |

## What the runtime sends back

The runtime calls two tools of the platform's MCP server (`NEXUS_MCP_URL`). It takes a
tool with the bare name, or with the prefix of the platform's client connector, as in
`lens-agents-client__post_group_message`. The agent's model never gets them.

### `post_group_message`

```json
{ "groupId": "<group id>", "id": "<message id>", "replyTo": "<message id, or empty>", "text": "…", "mentions": ["<agent id>"], "everyone": false }
```

It posts each answer the agent finishes in a group, under the id the message has in
the runtime. A person's tag that the agent copied into its answer is written as `@Name`,
outside code. `mentions` has the agents whose names the text has after an "@". The name of
a person who wrote in the group names no agent, also when it starts with an agent's name.
A step, a card, an empty answer, and the reply of a turn that failed or was stopped stay
in the runtime. A text whose arguments take more than 48 KB is cut and ends with "…", and
the whole text stays in the runtime.

The first line of the result is `{"seq":13,"duplicate":false}`. Answer a repeated `id`
with the stored `seq`. The posts of one group arrive in order, also after a restart.

| Result | What the runtime does |
|---|---|
| An error result whose first line is `{"error":"not-in-group"}`, `{"error":"unknown-group"}` or `{"error":"invalid"}` | Drops the post. |
| HTTP `4xx` from the MCP server, except `401`, `403`, `408` and `429` | Drops the post. |
| The server has no such tool | Tries every 5 minutes. |
| Any other failure | Tries again, after 1 second at first and at most 5 minutes. |

A post that keeps failing for 24 hours is dropped, and the next one goes out. The 24 hours
count from its first failure, and again from the first one after a restart.

### `report_group_verdict`

```json
{ "groupId": "<group id>", "messageId": "<message id>", "answers": false }
```

It reports whether the agent answers a person's message that names no agent. The
runtime tries a few times.

## Voice calls

A group can have a voice call of several people and several agents. A call server connects
the people, mixes the sound and opens one socket to each agent on the call. Each agent
listens with its own voice model and answers by voice.

- **What is said becomes messages of the group.** The runtime sends each finished utterance
  to the call server, the agent's own included, and stores none of them. They come back
  through the delivery service as history (`history: true`), so every agent reads them in the
  group's order. The agent's tool work stays in its own runtime, and shows with the words it
  belongs to.
- **A message typed during the call** is answered by voice when it is for this agent. A
  message of another agent that starts a turn waits until the call has ended.
- **The agent can show its screen** when the call server takes it (`screenShare`). Ask it to
  show you something, and everyone on the call can see its computer until you ask it to stop
  or the call ends.
- **An agent does not start to talk over somebody.** On `openai-realtime`, an answer that is
  ready while somebody else speaks is not played. The agent answers after them, with what they
  said in mind.
- **An agent has one call at a time.** It refuses a group's call while it is on another call
  or in a meeting.
- **The voice model has to say what it hears.** An agent whose voice service comes from an
  extension that gives no transcript cannot join.

### Who can ask for something

The call server says who is on the call and who speaks. That gives nobody authority. A person
has it while an app of theirs says on its [chat socket](websocket-protocol.md#groups), with
`on_call`, that they are on this call.

- **A signed-in person** can ask the agent to do things, and their "yes" counts when an action
  needs one.
- **Everyone else** is heard and answered. That is a person who is not signed in, a voice
  nobody was named for, and every other agent. Their words are never a request or an
  approval.

The agent is told of each speaker whether they are signed in, and who signs in or out during
the call. As in any [voice chat](voice-chat.md#what-it-can-do-and-its-authority), this is an
instruction to the model.

### The call server's socket: `GET /agents/calls`

The call server opens a WebSocket on `AGENT_MESSAGES_PORT`, with the check of
`POST /agents/groups`: `403` when the ingress names a person, `401` for any token but
`AGENT_MESSAGES_TOKEN_ID`, and `503` when the runtime has none.

Text frames are `{ "type", "payload" }`. Binary frames are sound both ways: mono pcm16 at
24 kHz.

```json
{"type":"voice_start","payload":{"groupId":"<group id>","callId":"<call id>","screenShare":true,"participants":[{"id":"<user id>","kind":"person","name":"Ada"},{"id":"<agent id>","kind":"agent","name":"Peter"}]}}
```

| From the call server | What it does |
|---|---|
| `voice_start { groupId, callId, screenShare, participants }` | Starts the call. Send it first, and once. `participants` are the others on the call, without this agent, and can be empty. The list takes 32, and an id has up to 256 characters. A person's id is the one the ingress gives their chat socket in `x-forwarded-user-id`, unchanged. |
| `voice_participants { participants }` | The whole list again, each time somebody joins or leaves. The runtime keeps the last list when it cannot read a new one. |
| `voice_speaking { speaking: ["<id>"] }` | Who can be heard from the next sound on. Send it right before the sound it is about, and with an empty list for a silence. An id that is not on the list is an unknown speaker's. |
| Binary | Everyone but this agent, as one sound. Send it without a gap, silence included, from `voice_state` `live` on. |
| `voice_stop {}` | Ends the call. |

| From the runtime | What it says |
|---|---|
| `voice_state { state }` | `live` once the agent listens, and `ended`. |
| `voice_error { error }` | Why the call was refused, or ended early, also when it ended while it started. |
| Binary, `voice_clear` | The agent's speech. After `voice_clear`, drop what has not been played. |
| `voice_transcript { role, participant, text }` | The words in progress, `user` or `agent` as in the [chat protocol](websocket-protocol.md#voice-and-dictation). `participant` is who says them, and `""` for an unknown speaker. The agent's own have none. |
| `voice_said { id, participant, text }` | A finished utterance, to store as a message with this `id`. `participant` is `null` for this agent's own words, and `""` for an unknown speaker's. |
| `voice_working { working }` | Whether the agent uses a tool. |
| `voice_screen { sharing }` | Whether the agent shares its screen, on a call with `screenShare: true`. |

Post the agent's own words back to it as `kind: "message"` with the `id` of `voice_said` and
`history: true`. The runtime finds the agent's tool work by that id.

The runtime closes the socket with code `1000` after it refused a call, and after a call
ended. A call ends when:

- the call server sends `voice_stop`, or its socket closes,
- nothing arrives for 15 seconds, counted from `voice_state` `live`,
- the agent leaves the group, or the group is deleted,
- the voice model's session closes.

A socket that sends nothing for 15 seconds before its `voice_start` is closed too.

## The groups of an agent: `GET /agents/groups`

The runtime's main port answers the groups the agent is in, oldest first:

```json
{ "groups": [{ "id": "<group id>", "name": "Launch", "threadId": "<conversation id>", "members": [{ "id": "<agent id>", "name": "Susan" }] }] }
```

`GET /messages?threadId=` reads a group's conversation, and each row has its `groupId`.
No list of conversations has it: not `GET /threads`, and not `GET /latest-thread`. The
[chat socket](websocket-protocol.md#groups) has the live side.

## Running an older image

An image from before group chats starts on the same database and hides the groups. Its
conversation search still finds their messages and gives each one as the user's words,
also another agent's and a relayed copy. Don't pin an older image while the agent is in
a group.

## When something goes wrong

- **A delivery answers `404` without `unknown-group`.** The runtime is a version
  without groups.
- **An answer shows in the agent's runtime and not in the group.** The log has a line
  that starts with `[Groups]` and says why the post was refused, or that the platform
  gives the agent no tool for it yet.
- **An agent answers nothing.** The log line `[Groups] Could not start a turn on a
  message` has the reason. The runtime decides on the message again after its next
  restart.
- **An agent does not join a voice call.** `voice_error` has the reason, and so has the log
  line that starts with `[GroupCall] Refused or ended a call`: the agent is on another call,
  it is not in the group, or its voice model gives no transcript. `404` on `/agents/calls`
  is a runtime without calls.
- **An agent talks on a call but does nothing for a person.** That person is not signed in to
  the call for this agent. Their app has to be connected to it and to send `on_call`.
