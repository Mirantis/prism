//! Two slash commands: `/hello` replies to the user, and `/hello-agent` sends
//! a prompt to the agent.

use prism_extension::commands::{Command, Invocation, Outcome};
use prism_extension::{Error, ErrorCode, Extension, store};

struct Hello;

impl Extension for Hello {
    fn commands() -> Vec<Command> {
        vec![
            Command {
                name: "hello".into(),
                description: "Greets someone".into(),
                argument_hint: Some("[name]".into()),
            },
            Command {
                name: "hello-agent".into(),
                description: "Asks the agent to reply with a text".into(),
                argument_hint: Some("<text>".into()),
            },
        ]
    }

    fn run_command(invocation: Invocation) -> Result<Outcome, Error> {
        match invocation.name.as_str() {
            "hello" => {
                count_run()?;
                let name = match invocation.arguments.as_str() {
                    "" => "world",
                    name => name,
                };
                Ok(Outcome::Reply(format!("Hello, {name}!")))
            }
            "hello-agent" => Ok(Outcome::Prompt(format!(
                "Reply with exactly: {}",
                invocation.arguments
            ))),
            name => Err(Error::new(
                ErrorCode::InvalidInput,
                format!("unknown command: {name}"),
            )),
        }
    }
}

/// Adds one to the `runs` counter, a little-endian `u64` in the store.
fn count_run() -> Result<(), Error> {
    let runs = store::get("runs")
        .and_then(|value| value.try_into().ok())
        .map_or(0, u64::from_le_bytes);
    store::set("runs", &(runs + 1).to_le_bytes())
        .map_err(|message| Error::new(ErrorCode::Internal, message))
}

prism_extension::export!(Hello, name = "Hello command");
