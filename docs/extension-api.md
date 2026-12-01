# Extension API

The interface between Prism and a [Prism Extension](extensions.md), version
**1.0.0**. It is a WebAssembly component interface: the WIT package
`prism:extension@1.0.0` in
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

    export commands;
    export llm;
    export embeddings;
    export realtime;
}
```

An extension exports all four interfaces. One that provides no commands
returns an empty list from `commands.list`, and the same for the `providers`
function of `llm`, `embeddings` and `realtime`. The crate's `Extension` trait does this for every
method an extension does not implement.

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
  "env": ["EXAMPLE_BASE_URL", "EXAMPLE_API_KEY"]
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

The owner allows `hosts` and `env` by enabling the extension. When a new file
of an enabled extension declares other `hosts` or `env`, it stays disabled until
the owner enables it again.

## Calls and limits

Each call into an extension runs in a fresh instance, so calls do not share
memory and never wait for each other. A streamed model call keeps its instance
until the stream ends. Keep state across calls in `store`.

- One instance may use at most **64 MiB** of memory, all its memories together.
- One call may run at most 5 billion WebAssembly instructions, about **five
  seconds of CPU**. Time spent waiting in an import, such as `http`, does not
  count. Each `chat-stream.next` call gets its own budget.
- A call that loads the extension, runs a command or embeds may take at most
  **2 minutes**, and one call of a model stream or a realtime session at most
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
`agent-guide`, `attach`, `compact`, `config`, `copy`, `cron-model`, `detach`,
`exit`, `extensions`, `goal`, `heartbeat`, `heartbeat-model`, `help`, `model`,
`model-mode`, `plugins`, `rename`, `save`, `schedules`, `skills`, `update` and
`webhooks`.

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
1.x Prism. An extension built for a later 1.x loads on an earlier Prism when it
uses nothing that Prism lacks; otherwise it is not loaded, and the extension
list says why. An extension built for another major version is refused.
