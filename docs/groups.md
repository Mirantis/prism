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
