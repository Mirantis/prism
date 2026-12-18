# Extension API

The interface between Prism and a [Prism Extension](extensions.md), version
**1.4.0**. It is a WebAssembly component interface: the WIT package
`prism:extension@1.4.0` in
[`extensions/wit/extension.wit`](../extensions/wit/extension.wit) is its exact
definition, and this page describes what each call means. Extensions are
written in Rust with the `prism-extension` crate, which wraps this interface;
the WIT names below are the crate's names in kebab case.

## The component

An extension is one component that targets WASI 0.2 (`wasm32-wasip2`) and the
world `extension`:

```wit
world extension {
    import log;
    import store;
    import http;
    import websocket;
    import model;          // since 1.1.0
    import conversation;   // since 1.1.0
    import page-refresh;   // since 1.2.0

    export commands;
    export llm;
    export embeddings;
    export realtime;
    export tools;          // since 1.1.0
    export tool-policy;    // since 1.1.0
    export triggers;       // since 1.1.0
    export pages;          // since 1.2.0
    export worker;         // since 1.3.0
    export hooks;          // since 1.4.0
}
```

An extension exports every interface. One that provides no commands returns an
empty list from `commands.list`, and the same for the `providers` function of
`llm`, `embeddings` and `realtime`. Prism calls `tools`, `tool-policy`,
`triggers`, `pages`, `worker` and `hooks` only when the details declare the feature, and a
component built for 1.0.0, which has none of them, loads unchanged. The crate's `Extension` trait
gives a default for every method an extension does not implement.

From WASI, an extension gets its declared environment variables, clocks and
random numbers. It gets no files, no sockets, no processes and no arguments.
Standard error goes to Prism's report of a failed call, so a panic message is
shown with the failure.

## Details

The component holds a custom section named `prism-extension` with UTF-8 JSON.
Prism reads it without running the extension. The crate's `export!` macro
writes it from `Cargo.toml` and the macro's arguments.

```json
{
  "interface": "1.0.0",
  "id": "hello-command",
  "name": "Hello command",
  "version": "0.1.0",
  "author": "Prism Authors",
  "license": "Apache-2.0",
  "source": "https://github.com/Mirantis/prism",
  "description": "Says hello.",
  "hosts": ["api.example.com", "*.example.org", "$EXAMPLE_BASE_URL"],
  "env": ["EXAMPLE_BASE_URL", "EXAMPLE_API_KEY"],
  "model": true,
  "toolPolicy": true,
  "resultFilter": true,
  "hooks": ["prompt-submit", "before-tool"],
  "prompt": "Use the word_count tool when the person asks how long a text is.",
  "tools": [{ "name": "word_count", "description": "Counts the words of a text.",
              "parameters": { "type": "object", "properties": { "text": { "type": "string" } } } }],
  "triggers": [{ "name": "feed", "description": "New feed items.", "intervalSeconds": 300 },
               { "name": "push", "description": "Pushed feed items.", "webhook": true }],
  "pages": [{ "name": "activity", "title": "Tool activity", "refreshSeconds": 30 }]
}
```

| Field | Rule |
|-------|------|
| `interface` | The interface version the extension was built for. Prism loads an extension with the same major version. |
| `id` | `[a-z][a-z0-9_-]{0,63}`. The crate uses the crate name. An install with an id that is installed replaces that extension. |
| `name`, `author`, `license` | Required, not empty. |
| `version` | Required, a semantic version such as `1.2.0`. |
| `source` | Optional. An `https:` URL; Prism drops any other value. |
| `description` | Optional. |
| `hosts` | The hosts `http.send` and `websocket.connect` may call: a host name, `*.` and a domain for its subdomains, or `$NAME` for the host of the URL in environment variable `NAME`, which `env` must list. A host name must resolve to public internet addresses; a `$NAME` host may have any address. |
| `env` | The environment variables the extension can read. Prism refuses an extension that lists one of its own variables. |
| `model` | Optional. The extension calls `model.complete`. |
| `toolPolicy`, `resultFilter` | Optional. Prism calls `tool-policy.check` before every tool call, or `tool-policy.filter` on every result. |
| `hooks` | Optional. The [hooks](#hooks) Prism calls: `conversation-start`, `prompt-submit`, `before-tool`, `after-tool` and `turn-end`. |
| `prompt` | Optional. At most 4,000 characters, added to the agent's system prompt while the extension is enabled. |
| `tools` | Optional. Each tool's `name` (`[a-z][a-z0-9_-]{0,63}`, unique), `description` and `parameters`, a JSON Schema object. |
| `triggers` | Optional. Each trigger's `name` (the same rule), `description`, and either `intervalSeconds` (60 to 604800, one week) or `webhook: true`. |
| `worker` | Optional. Set to `true` to run a [background worker](#worker) while enabled. |
| `pages` | Optional. Each page's `name` (the same rule) and `title`, which the web UI's sidebar shows, and an optional `refreshSeconds` (1 to 86400, one day). |

The owner allows `hosts`, `env`, `model`, `toolPolicy`, `resultFilter`, `worker`,
`hooks` and `prompt` by enabling the extension. When a new file of an enabled extension
declares others, it stays disabled until the owner enables it again.

The crate's `export!` macro takes these as optional arguments, in this order
after `name`, `hosts` and `env`: `model`, `tool_policy`, `result_filter`,
`prompt`, `tools` (a `&[ToolSpec]`), `triggers` (a `&[TriggerSpec]`),
`pages` (a `&[PageSpec]`), `worker` and `hooks` (a list of `Hook`s).

## Calls and limits

Each call runs in a fresh instance. A stream, realtime session or background
worker keeps its instance between steps. Share data across instances in `store`.

- One instance may use at most **64 MiB** of memory, all its memories together.
- One call may run at most 5 billion WebAssembly instructions, about **five
  seconds of CPU**. Time spent waiting in an import, such as `http`, does not
  count. Each `chat-stream.next` call gets its own budget.
- A call that loads the extension, runs a command or embeds may take at most
  **2 minutes**, and one step of a model stream, realtime session or worker at most
  **10 minutes**, waiting included.
- A trap, a panic or a call over its limit fails that call only. Prism shows the
  reason and keeps the extension loaded.

`list` and the three `providers` functions run once each time the extension
loads: at install, at Prism's start, when it is enabled, and when a development
file is added or moved in.

## Errors

Calls that can fail return `result<_, error>`:

```wit
enum error-code { invalid-input, unauthorized, rate-limited, unavailable, internal }
record error { code: error-code, message: string }
```

Prism shows `message` to the user for a command, and in the turn's error for a
provider. Write it for the user to read.

## Imports

### `log`

```wit
enum level { debug, info, warn, error }
write: func(level: level, message: string);
```

Writes to Prism's log under the extension's id.

### `store`

```wit
get: func(key: string) -> option<list<u8>>;
set: func(key: string, value: list<u8>) -> result<_, string>;
delete: func(key: string);
keys: func(prefix: string) -> list<string>;
```

A key-value store of the extension's own, kept in Prism's database. It survives
a restart and an update, and uninstalling the extension removes it. A key is at
most 512 bytes, a value at most 1 MiB, and one extension at most 16 MiB in all;
`set` fails past a limit. `keys` returns the keys that start with `prefix`, in
byte order.

### `http`

```wit
record header { name: string, value: string }
record request {
    method: string,
    url: string,
    headers: list<header>,
    body: option<list<u8>>,
    timeout-ms: option<u32>,
}
resource response {
    status: func() -> u16;
    headers: func() -> list<header>;
    read: func() -> result<option<list<u8>>, string>;
}
send: func(request: request) -> result<response, string>;
```

`send` returns when the response headers arrive; `read` returns the body chunk
by chunk and none at its end, so a server-sent event stream is read as it
arrives. Only `http` and `https` URLs to a host in `hosts` are sent, under the
address rule of `hosts`. Prism does
not follow a redirect: the extension gets the 3xx response. A request may take
`timeout-ms`, and at most 10 minutes.

### `websocket`

```wit
variant message { text(string), binary(list<u8>) }
resource connection {
    send: func(message: message) -> result<_, string>;
    receive: func(timeout-ms: u32) -> result<option<message>, string>;
    close: func();
}
connect: func(url: string, headers: list<header>) -> result<connection, string>;
```

`connect` opens a `ws` or `wss` connection to a host in `hosts`, under the
address rule of `hosts`, with `headers` on the handshake, through `HTTPS_PROXY`
when one is set. A connect or a `send` may take 30 seconds. `receive` waits at most
`timeout-ms`, and at most 60 seconds, and returns none when no message came; it
answers pings itself. After the far end closes, `send` and `receive` fail.

### `model`

```wit
enum role { user, assistant }
record message { role: role, text: string }
record request {
    system: option<string>,
    messages: list<message>,
    max-output-tokens: option<u32>,
    classification: bool,
}
complete: func(request: request) -> result<string, error>;
```

`complete` answers with the agent's model and returns the reply's text. With
`classification`, it uses the agent's classification model, a smaller and
faster one. Prism counts the call as the agent's spend under the purpose
`extension`, and holds it while the computer is held for a secure sign-in. An
extension whose details do not declare `model` gets `unauthorized`.

### `conversation`

```wit
notify: func(conversation-id: string, text: string) -> result<_, error>;
show-ui: func(conversation-id: string, spec: string) -> result<_, error>;
```

Both work only for the conversation Prism handed the extension in the same
call: a command's `conversation-id`, or a tool call's. `notify` stores the text,
at most 20,000 characters, in the conversation as the runtime's report from the
extension, and the agent answers it; the agent reads it as the extension's
words, never the person's. `show-ui` posts a UI built from the catalog of the
agent's `show_ui` tool: `spec` is the same JSON, a map of elements by id and the
id of the root element. A spec that breaks the catalog's rules fails with the
issues to fix. A press of one of its buttons reaches the agent as the agent's
own UI does. A command that posted a UI may reply with empty text, and the
clients then show no reply.

### `page-refresh`

```wit
refresh: func(page: string) -> result<_, error>;
```

Every open copy of `page` reads it again with `pages.render`. Call it from a
tool call, a tool policy check, a trigger poll, a worker step or a command after the page's
data has changed. Never call it from `render`. A `press` does not need it:
Prism draws the page again after every press. Prism sends the refreshes of a
page within a tenth of a second as one. A page the details do not list fails
with `invalid-input`.

## Exports

### `commands`

```wit
record command { name: string, description: string, argument-hint: option<string> }
record invocation { name: string, arguments: string, conversation-id: string }
variant outcome { reply(string), prompt(string) }

list: func() -> list<command>;
run: func(invocation: invocation) -> result<outcome, error>;
```

The web UI and the terminal UI show each command as `/name` with its
description and argument hint. A name is lowercase letters, digits and `-`,
starts with a letter and is at most 32 characters.

`run` gets the text after the command name, trimmed, and the id of the
conversation it ran in. `reply` text is shown to the user and not to the model.
`prompt` text, at most 20,000 characters, is sent to the agent in that
conversation as the runtime's report of what the extension asked, never as the
user's words, and the agent's answer appears there.

A command is left out when its name is a built-in command of either client or
another enabled extension already provides it. Installed extensions claim names
before development ones. The reserved names are
`agent-guide`, `attach`, `compact`, `config`, `copy`, `detach`, `exit`,
`extensions`, `goal`, `heartbeat`, `heartbeat-model`, `help`, `model`,
`model-mode`, `plugins`, `rename`, `save`, `skills`, `task-model`, `tasks`,
`update` and `webhooks`.

### `tools`

```wit
record call-context { conversation-id: string, call-id: string }
record image { media-type: string, data: list<u8> }
record tool-result { text: string, images: list<image> }
call: func(tool: string, arguments: string, context: call-context) -> result<tool-result, error>;
```

The model sees each tool the details declare as `ext__<id>__<name>`, with its
description and schema, beside the agent's own tools. The tool risk gate checks
every call. `arguments` is a JSON object; `conversation-id` is empty in a run
with no conversation, such as a heartbeat. The model reads `text`, then sees
each image. An error reaches the model as the tool's error. A call may take 2
minutes.

### `tool-policy`

```wit
enum prompt-source { person, agent, task }
record tool-call { tool: string, arguments: string, conversation-id: string, source: prompt-source }
variant decision { pass, refuse(string) }
check: func(call: tool-call) -> decision;
filter: func(tool: string, conversation-id: string, text: string) -> option<string>;
```

`check` runs before every tool call when the details declare `toolPolicy`,
before the tool risk gate. `refuse` stops the call, and the model reads the
reason as the tool's error. `source` says who asked for the turn: the person (in a
voice chat or a meeting, whoever speaks), another agent of the project, or the
runtime (its report, or a run it starts itself, such as a heartbeat). A trap, a timeout or a
failed instance refuses the call.

`filter` runs on every tool result and tool error when the details declare
`resultFilter`, before the result is stored and before the person sees it. Prism
passes each text of the result: a text part as its text, any other part and a
structured result as JSON; an image is kept. Return the text to store, or none to
keep it. Keep JSON valid, so the result keeps its shape. A failed filter turns
the call into an error that says the result was withheld.
Return the same text for the same input: Prism replays stored results.

### `hooks`

```wit
enum source { person, agent, task }
record tool-profile { name: string, input: string, %result: option<string> }
record tool-call {
    call-id: string, tool: string, arguments: string,
    conversation-id: string, source: source, profile: option<tool-profile>,
}
variant tool-decision { pass, refuse(string) }
variant result-action { pass, add-context(string), replace(string) }
variant prompt-decision { pass, add-context(string), refuse(string) }
conversation-start: func(conversation-id: string) -> option<string>;
prompt-submit: func(conversation-id: string, text: string, source: source) -> prompt-decision;
before-tool: func(call: tool-call) -> tool-decision;
after-tool: func(call: tool-call, %result: string, is-error: bool) -> result-action;
turn-end: func(conversation-id: string, source: source, continuation: bool) -> option<string>;
```

Prism calls a hook only when the details list it. Extensions that list the same
hook are called at the same time, and their answers combine in the order of the
extension list. `after-tool` is the exception: it runs in the order of the
extension list, and each extension gets the result as the one before it left it.
Text that a hook adds is at most 20,000 characters, and the model reads it as the
extension's, not the person's.

- `conversation-start` runs once in a new chat conversation, before the first
  model request. The model reads the text after the first message. A failed
  hook adds nothing.
- `prompt-submit` runs on each chat message from the person or from another
  agent, and on each answer to a question card, before Prism stores it. `refuse`
  drops the message: Prism neither stores nor answers it, and the sender sees the
  reason. A refused card answer leaves the card open. `add-context` adds text
  that the model reads after the message. A failed hook refuses the message, and
  the sender reads that the extension could not check it. A later turn in a
  Slack thread still reads a refused message, because Prism reads the thread
  from Slack.
- `before-tool` runs before every tool call, beside `tool-policy.check`. `refuse`
  stops the call, and the model reads the reason as the tool's error. A failed
  hook refuses the call.
- `after-tool` runs on every tool result and tool error, after every
  extension's `tool-policy.filter` and before the result is stored. `result` is the result
  as JSON, or the error's message as a JSON string. `replace` returns a whole
  result of the same shape. `add-context` adds text after the result: after a
  text result, as a text part of an MCP result, or in the `extensionContext`
  field of another object. A scheduled task's code step reads its result
  without that context. A failed hook, or a replacement that is not JSON,
  turns the call into an error that says the result was withheld.
- `turn-end` runs when a chat turn ends without an error and without a stop. A
  reason makes the agent go on: Prism stores it as the extension's report, and
  a new turn answers it. That turn's `turn-end` call has `continuation` true.
  Prism stops asking after three continuations in one exchange. A failed hook
  gives no reason.

`call-id` is the same in `before-tool` and `after-tool` of one call. `profile`
describes a call in the portable shape of the
[Agent Plugins 1.1.0 tool profiles](https://agent-plugins.org/specification#736-pretooluse),
with absolute paths:

| `name` | Tools | `input` | `result` |
|--------|-------|---------|----------|
| `shell` | `shell_exec`, `shell_spawn`, `monitor` | `{ command }` | `{ output, exit_code }` from `shell_exec`, none from the others |
| `file.read` | `shell_read_file` | `{ path }` | `{ content: [{ type: "text", text }] }` or `{ error }` |
| `file.modify` | `shell_write_file`, `shell_edit_file` | `{ operations: [{ kind, path }] }` | `{}` or `{ error }` |
| `web.fetch` | `web_fetch` | `{ url }` | none |
| `mcp` | Every MCP tool | `{ name, arguments }`, with the server's own tool name | The MCP result |

### `triggers`

```wit
record event { id: string, request: string }
record batch { events: list<event>, cursor: option<string> }
poll: func(trigger: string, cursor: option<string>) -> result<batch, error>;
record webhook-request { headers: list<header>, body: list<u8> }
verify: func(trigger: string, request: webhook-request) -> result<list<event>, error>;
```

Prism calls `poll` for an enabled extension's polled trigger every
`intervalSeconds`, with the `cursor` of the last batch, and keeps the new one.
A restart keeps the schedule and the cursor. A webhook trigger receives `POST
/agents/extensions/<id>/triggers/<name>` on the webhook receiver's port; Prism
passes the request body to `verify` as it was sent, and an error answers the
sender 401.

Prism drops an event whose `id` it has seen (the last 100 per trigger) and
takes at most 20 events at a time. After a poll with more, Prism keeps the old
cursor, so the next poll returns the rest. A poll of more than 100 events would
outrun that memory, so Prism takes its new cursor and logs the events it dropped;
page such a source in batches of at most 100. A webhook answer counts the events
it dropped as `dropped`. The new events of a poll or a request become
one message in the owner's latest web conversation, the runtime's report of
each event's `request` (at most 2,000 characters each), and the agent answers
it.

### `worker`

```wit
step: func() -> result<u32, error>;
```

Set `worker = true` in `export!` and implement `Extension::worker_step` to
keep a feed open even when everyone closes the page. Return the delay before
the next step in milliseconds (minimum 100). For a WebSocket feed, keep the
connection between steps, receive a message with a timeout, save the latest
data in `store` and call `pages::refresh` when the data changes.

One worker runs per enabled extension. After an error or timeout, Prism logs
the failure and retries with a fresh instance after an increasing delay of
up to a minute. Save any cursor you need after a restart in `store`.

### `pages`

```wit
render: func(page: string) -> result<string, error>;
press: func(page: string, element-id: string) -> result<_, error>;
```

The web UI lists each page the details declare in its sidebar while the
extension is loaded. `render` draws the page as a UI spec in the catalog of the
agent's `show_ui` tool: a map of elements by id and the id of the root element.
Prism calls it when the page opens and after each `refresh`. A page with
`refreshSeconds` (`refresh_seconds: Some(2)` in Rust) is also read at that
interval while a tab shows it, so fetch fresh data in `render`. After a failed
refresh, the last update stays visible with the error.

A page has none of the
catalog's maximum sizes and counts; it keeps the minimums and the rules that
drawing it needs, such as one cell per column. A `Table` may have no rows. An
`Image` gives its `attachment` as a `data:` URI
of a base64 PNG, JPEG, GIF or WebP image; the crate's `pages::image` builds one.
An error, or a spec that breaks the rules, is shown on the page with the
issues to fix.

`press` runs when the person presses a `Button` on the page, with the button's
element id. A button can be pressed again. Every open copy of the page draws
again after the call, and an error is shown on the page.

### `llm`

```wit
record provider {
    name: string,
    models: list<string>,
    default-model: string,
    classification-model: string,
}
providers: func() -> list<provider>;
chat: func(request: chat-request) -> result<chat-stream, error>;
resource chat-stream {
    next: func() -> result<option<chat-event>, error>;
}
```

`LLM_PROVIDER=extension:<name>` selects a provider by `name`: lowercase letters,
digits and `-`, not the name of a built-in provider. Prism uses `default-model` for chat turns
when the agent names no model, and `classification-model` for short
classification calls.

`chat` starts one model call. The request:

| Field | Meaning |
|-------|---------|
| `provider`, `model` | The provider's name and the model id. |
| `messages` | `list<message>`; a message is a `role` (`system`, `user`, `assistant`, `tool`) and `parts`. |
| `tools` | `name`, `description` and `parameters`, a JSON Schema object as text. |
| `tool-choice` | `auto`, `none`, `required`, or `named(tool name)`. |
| `response-format` | `text`, or `json` with an optional JSON Schema as text, a name and a description. |
| `max-output-tokens`, `temperature`, `top-p`, `stop-sequences`, `reasoning` | Optional sampling settings. `reasoning` is `none`, `minimal`, `low`, `medium` or `high`. |

A part is one of:

| Part | Meaning |
|------|---------|
| `text(string)` | Text. |
| `file(file)` | A `media-type` and its bytes, such as an image. |
| `reasoning(string)` | An assistant's earlier reasoning text. |
| `tool-call(tool-call)` | An assistant's call: `id`, `name` and `arguments`, a JSON object as text. |
| `tool-result(tool-result)` | A tool message's result: `call-id`, `name`, `output` as text or as JSON when `is-json`, and `is-error`. |

`chat` returns a stream. Prism calls `next` until it returns none:

| Event | Meaning |
|-------|---------|
| `text-delta(string)` | More of the reply's text. |
| `reasoning-delta(string)` | More of the model's reasoning. |
| `tool-call(tool-call)` | One complete tool call. |
| `finish(finish)` | The last event: the `finish-reason` (`stop`, `length`, `tool-calls`, `content-filter`, `error`, `other`) and the `usage`. |

`usage` counts tokens: `input-tokens` is every input token, cache reads and
writes included; `cache-read-tokens` and `cache-write-tokens` are the cached
part; `output-tokens` includes `reasoning-tokens`. Prism records and prices
each call from it.

An error from `chat` fails the call before it starts; an error from `next`
ends the stream. Either reaches the user as the turn's error.

### `embeddings`

```wit
record provider { name: string, models: list<string>, default-model: string }
record embed-request { provider: string, model: string, inputs: list<string> }
record embed-response { vectors: list<list<f32>>, input-tokens: u32 }

providers: func() -> list<provider>;
embed: func(request: embed-request) -> result<embed-response, error>;
```

`EMBEDDING_PROVIDER=extension:<name>` selects a provider by `name`, with the rules of an LLM
provider name. `embed` returns one vector per input, in input order. Each vector
has exactly **1024** values, the size of Prism's memory index; any other size
fails the call.

### `realtime`

```wit
record provider {
    name: string,
    models: list<string>,
    default-model: string,
    voice: string,
    man-voice: string,
}
providers: func() -> list<provider>;
open-voice: func(config: voice-config) -> result<voice-session, error>;
open-dictation: func(config: dictation-config) -> result<dictation-session, error>;
```

`REALTIME_PROVIDER=extension:<name>` selects a provider by `name`, with the rules of an LLM
provider name. It gives the agent its voice in voice chat and meetings, and it
transcribes dictation. The agent speaks with `voice` or `man-voice`, the one its
name suggests.

**Voice.** `open-voice` starts one call's voice session and returns it once the
session is ready:

| Field of `voice-config` | Meaning |
|-------------------------|---------|
| `provider`, `model`, `voice` | The provider, its `default-model` and the voice to speak with. |
| `agent-name` | The name the agent answers to. |
| `instructions` | The session's instructions. |
| `opening-context` | What the session opens knowing; give it to the model once, as a user message. |
| `functions` | The functions the model may call: `name`, `description` and `parameters`, a JSON Schema object as text. |
| `sample-rate` | The rate of the audio in both directions, pcm16 mono: 24000 for voice chat, 48000 for meetings. Refuse a rate you cannot convert. |

The model takes its own turns. Prism sends input with `voice-session.send`:

| Input | Meaning |
|-------|---------|
| `audio(list<u8>)` | What the room says, pcm16 mono at `sample-rate`. |
| `function-result(function-result)` | The answer to a `function-call` event: `call-id` and `output`. Answer the model after it. |
| `note(string)` | Text for the model to know, without answering it. |
| `respond` | Answer now, as when the agent greets the room. |
| `interrupt` | Stop the answer in progress. |
| `functions(list<function>)` | The functions the model may call from now on. |

and polls `voice-session.next(timeout-ms)` for events, about every 20 ms:

| Event | What Prism does |
|-------|-----------------|
| `audio(list<u8>)` | Plays the speech, pcm16 mono at `sample-rate`. |
| `function-call(function-call)` | Runs the function and sends its `function-result`. |
| `speech-started` | Stops the speech it has queued, because a person took the floor. |
| `response-done(usage)` | Records the answer's spend: input and output text and audio tokens, and the cached input. |

An error from `send` or `next` ends the session, and Prism tells the call that
the agent lost its voice. Prism closes the session by dropping it.

**Dictation.** `open-dictation` starts one dictation with the `provider`, its
`default-model` and `sample-rate` 24000. Prism sends `audio(list<u8>)` while the
user holds the button and `commit` when the user lets go, and polls `next` for
`delta(string)`, more of the transcript, and `result(dictation-result)`, the last
event: the whole transcript as `text`, empty when the recording had no speech,
and the transcription's token counts as `usage` when the provider reports them.
Prism sends `commit` itself after 5 minutes of audio, and waits 30 seconds for
the result after `commit`.

## Versions

The interface follows semantic versioning. A Prism release that changes it in a
minor version only adds to it, so an extension built for 1.0.0 loads on every
1.x Prism. 1.1.0 added the `model` and `conversation` imports, the `tools`,
`tool-policy` and `triggers` exports, and their fields in the details. 1.2.0
added the `page-refresh` import, the `pages` export and the `pages` field. 1.3.0
added the `worker` export and field and the page option `refreshSeconds`. 1.4.0
added the `hooks` export and field. An
extension built for a later 1.x loads on an earlier Prism when it
uses nothing that Prism lacks; otherwise it is not loaded, and the extension
list says why. An extension built for another major version is refused.
