# Extensions

A Prism Extension adds slash commands, pages of the web UI, or LLM, embedding or
realtime providers, to Prism, with no restart and no new release. An extension is one `.wasm` file,
written in Rust. It runs inside the Prism runtime in a sandbox: it reaches only
the hosts and environment variables it declares, and only after you enable it.
A broken extension cannot stop Prism.

## Install and manage extensions

Install an extension from any of the three clients:

- **Web UI:** open **Extensions** in the sidebar and press **Install extension**.
- **Terminal UI:** type `/extensions`, then press `i` and give the path.
- **CLI:** `prism extension install <file.wasm or https URL>`.

Installing an extension enables it and allows the hosts and environment
variables it declares. On the same page, in `/extensions` or
with `prism extension list|enable|disable|uninstall <id>`, you see each
extension's status and turn it on, off or remove it. An update is an install of
a newer file with the same id. Uninstalling removes the extension's stored data
too.

The list shows the hosts an extension calls, and the environment variables it
reads and which of them are not set. Set them where you set Prism's own
variables; Prism reads them when it starts. An extension cannot read Prism's own
credentials, such as a chat platform's tokens. Enabling allows the hosts and
variables the list shows you; when the extension declares others by then, Prism
refuses and shows the new ones. `prism extension enable` shows them and asks
before it enables; with no terminal to ask on, it enables only with `--yes`.

## Use what an extension provides

- **Tools** are functions the agent calls while it works, like its own tools.
  The tool risk gate checks each call.
- **Commands** appear in the command list of the web UI and the terminal UI
  next to the built-in commands. A command answers you directly, sends a
  message to the agent in the current conversation, or shows a UI there.
- **Pages** appear in the web UI's sidebar under **Extension pages**. The
  extension draws each page and updates it while it is open, and the page's
  buttons act in the extension.
- **A tool policy** sees every tool call the agent makes and can refuse one,
  for example a command your team does not allow. It cannot allow a call that
  Prism refuses.
- **A result filter** sees every tool result before it is stored and can change
  its text, for example to remove secrets.
- **Hooks** run when a conversation starts, when a message arrives, around every
  tool call and when the agent ends a turn. A hook can refuse your message, and
  you then see its reason; in a Slack thread the agent still reads the refused
  message in later turns. A hook can also add context for the agent, refuse a
  tool call, or ask the agent to go on.
- **Triggers** tell the agent about outside events, such as a new item in a
  feed. A trigger checks its source on a schedule, or receives a webhook at the
  URL the extension list shows, on the webhook port (turn on **Webhook
  receiver** on the [Webhooks](webhooks.md) page). The agent gets the new events
  as a message in your latest conversation.
- **Background workers** keep running when you close the page. Disable the
  extension to stop its worker. See `worker-counter` for a page that updates
  whenever its worker writes a new value.
- **Model access** lets an extension use the agent's model, which is billed as
  the agent's use.
- **A prompt section** is text the extension adds to the agent's instructions.
- **An LLM provider** is used when `LLM_PROVIDER` names it after `extension:`,
  for example `LLM_PROVIDER=extension:openai-compatible`. The provider decides
  its default chat and classification models; set the agent's model on the
  Profile page to pick another one it serves. Memory embeddings are then off
  unless `EMBEDDING_PROVIDER` is set.
- **An embedding provider** is used when `EMBEDDING_PROVIDER=extension:<name>`
  names it. It must return vectors of 1024 values.
- **A realtime provider** is the agent's voice in voice chat and meetings, and
  transcribes dictation, when `REALTIME_PROVIDER=extension:<name>` names it.
  Prism reads the realtime provider when it starts, so restart Prism after you
  install the extension.

Prism refuses a change that would stop the extension serving a selected
provider from serving it: a disable, an uninstall, an update without that
provider, or another extension that offers the same name. Change the variable
first. Where two extensions offer the same command or provider name, the one
installed first keeps it.

## Build an extension

Extensions are written in Rust with the `prism-extension` crate in
[`extensions/sdk`](../extensions/sdk). The
[examples](../extensions/examples) show one of each kind: a command, an
OpenAI-compatible LLM provider, an OpenAI-compatible embedding provider and an
OpenAI Realtime provider.

```rust
use prism_extension::commands::{Command, Invocation, Outcome};
use prism_extension::{Error, Extension};

struct Hello;

impl Extension for Hello {
    fn commands() -> Vec<Command> {
        vec![Command {
            name: "hello".into(),
            description: "Greets someone".into(),
            argument_hint: Some("[name]".into()),
        }]
    }

    fn run_command(invocation: Invocation) -> Result<Outcome, Error> {
        Ok(Outcome::Reply(format!("Hello, {}!", invocation.arguments)))
    }
}

prism_extension::export!(Hello, name = "Hello command");
```

The crate's `Cargo.toml` needs `crate-type = ["cdylib"]`, `version`, `authors`
and `license`; an `https:` `repository` is shown as the source link. Build with:

```bash
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

The file is `target/wasm32-wasip2/release/<crate name>.wasm`, with each `-` in
the crate name written as `_`. The `toolkit` example shows tools, a tool policy,
a result filter, model access and a prompt section, `feed-trigger` shows
both kinds of trigger, `tool-activity` follows the agent's tool calls, and
`live-clock` updates every second while its page is visible, and `house-rules`
uses every hook. An extension that
calls a service lists its hosts and variables in the macro, for example
`hosts = ["api.example.com"], env = ["EXAMPLE_API_KEY"]`. A host listed by
name must resolve to public internet addresses. `$NAME` in `hosts` allows the
host of the URL in variable `NAME`, at any address, such as a model server on
your network.

[Extension API](extension-api.md) describes every call an extension makes and
answers.

## Develop with hot reload

Move the built file into the development directory with `mv`. Prism reads the
directory again when a file is added, moved in or removed. The extension
appears in the list as `dev:<id>`, disabled: enable it once, and each later
build runs at once, until a build declares other hosts or environment
variables. Delete the file to unload it. Where an installed extension and a
development one offer the same command or provider name, the installed one
keeps it.

- When the agent's commands run on the host: `extensions-dev` in the data
  directory, `~/.prism/extensions-dev` on a native install and
  `/data/extensions-dev` in the Prism container.
- When they run in a Docker container: `/prism/extensions-dev` in that container.

The agent can build an extension the same way: its system prompt tells it where
this page and the development directory are. When its commands run in a Docker
container, that container has the Rust toolchain; on the host, install it with
`rustup` and `rustup target add wasm32-wasip2`. You enable what it builds.

## When an extension does not load

The extension list shows the status **failed** and the reason. The common ones:

- *the file is a WebAssembly module, not a component*: build with
  `--target wasm32-wasip2`.
- *the component has no `prism-extension` section*: export it with the
  crate's `export!` macro.
- *built for interface 2.0.0*: the extension needs a newer Prism.
- *the extension ran past its execution limit*: one call ran for more than about
  five seconds of CPU.
- *command /x is a built-in command* or *already provided by …*: that command
  is left out; the rest of the extension works.
- *The access it declares changed since it was enabled*: enable it again to
  allow the new access.
- *`NAME` belongs to the Prism runtime*: the extension declares one of Prism's
  own variables, which no extension may read.
- *the address is not public*: a host the extension names resolves to a private
  address. Give the URL in a variable the extension lists as `$NAME` instead.

A page that shows an error in place of its content names the cause: the
extension's own error, or the rules of the UI catalog that the page breaks.

When `LLM_PROVIDER=extension:<name>` names a provider that no enabled extension
provides, every model call fails with a message that says so, and the startup
log warns.
