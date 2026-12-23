//! The slash commands. They run locally and are never sent to the agent. Each
//! gets the chat state it needs and returns a short text the chat shows as a
//! SYSTEM line; an empty text shows nothing.

mod catalog;
mod conversation;
mod extension_commands;
pub mod files;
mod goal;
mod heartbeat;
mod session;
mod settings;
mod usage;

use crate::event::{AppEvent, Ctx, PanelId};
use crate::protocol::AttachmentMeta;

pub use conversation::new_conversation;
pub use extension_commands::{SlashTarget, list_commands, resolve_slash, run_extension};
pub use session::reason_text;

/// The name of the `/attach` command, shared with the path completion.
pub const ATTACH_COMMAND: &str = "/attach";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandId {
    Copy,
    Clear,
    Context,
    Diff,
    Feedback,
    Schedules,
    Webhooks,
    Config,
    Usage,
    AgentGuide,
    Rename,
    Model,
    HeartbeatModel,
    CronModel,
    ModelMode,
    Heartbeat,
    Goal,
    Skills,
    Plugins,
    Extensions,
    Compact,
    Attach,
    Detach,
    Save,
    Theme,
    Update,
    Help,
    Exit,
}

/// What a command acts on. The popup lists the commands by group, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Conversation,
    Automation,
    Agent,
    Files,
    App,
    /// The commands that extensions provide, listed after the built-ins.
    Extensions,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Conversation => "Conversation",
            Group::Automation => "Automation",
            Group::Agent => "Agent",
            Group::Files => "Files",
            Group::App => "App",
            Group::Extensions => "Extensions",
        }
    }
}

pub struct SlashCommand {
    pub id: CommandId,
    pub name: &'static str,
    pub description: &'static str,
    /// What follows the name, as the popup and `/help` show it.
    pub args: &'static str,
    /// Enter on the command's exact name completes it, so the argument can be typed.
    pub needs_args: bool,
    pub group: Group,
}

/// Every command, grouped, in the order the popup lists them.
pub const COMMANDS: &[SlashCommand] = &[
    SlashCommand {
        id: CommandId::Copy,
        name: "/copy",
        description: "Copy the last message to the clipboard",
        args: "",
        needs_args: false,
        group: Group::Conversation,
    },
    SlashCommand {
        id: CommandId::Compact,
        name: "/compact",
        description: "Summarize older history to free up context",
        args: "",
        needs_args: false,
        group: Group::Conversation,
    },
    SlashCommand {
        id: CommandId::Clear,
        name: "/clear",
        description: "Start a new conversation with empty context",
        args: "",
        needs_args: false,
        group: Group::Conversation,
    },
    SlashCommand {
        id: CommandId::Context,
        name: "/context",
        description: "Show what fills the context",
        args: "",
        needs_args: false,
        group: Group::Conversation,
    },
    SlashCommand {
        id: CommandId::Schedules,
        name: "/tasks",
        description: "Manage tasks (list, create, delete)",
        args: "",
        needs_args: false,
        group: Group::Automation,
    },
    SlashCommand {
        id: CommandId::Heartbeat,
        name: "/heartbeat",
        description: "Control the heartbeat",
        args: "status | start | stop | trigger | every Nm|Nh",
        needs_args: true,
        group: Group::Automation,
    },
    SlashCommand {
        id: CommandId::Goal,
        name: "/goal",
        description: "Set or manage a background goal",
        args: "<objective> | status | stop | pause | resume | list",
        needs_args: false,
        group: Group::Automation,
    },
    SlashCommand {
        id: CommandId::Webhooks,
        name: "/webhooks",
        description: "Manage webhook subscriptions (list, pause, edit)",
        args: "",
        needs_args: false,
        group: Group::Automation,
    },
    SlashCommand {
        id: CommandId::Model,
        name: "/model",
        description: "Set the agent model",
        args: "<id> | reset",
        needs_args: true,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::ModelMode,
        name: "/model-mode",
        description: "Show or switch Auto and Fixed model selection",
        args: "auto | fixed",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::HeartbeatModel,
        name: "/heartbeat-model",
        description: "Set the heartbeat model",
        args: "<id> | reset",
        needs_args: true,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::CronModel,
        name: "/task-model",
        description: "Set the task model",
        args: "<id> | reset",
        needs_args: true,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::AgentGuide,
        name: "/agent-guide",
        description: "Edit the agent guide in $EDITOR",
        args: "",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Rename,
        name: "/rename",
        description: "Rename the agent (up to 64 characters: letters, digits, spaces and - ' . &)",
        args: "<name>",
        needs_args: true,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Usage,
        name: "/usage",
        description: "Show how much of each coding agent's subscription is used",
        args: "",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Config,
        name: "/config",
        description: "View agent identity and config files",
        args: "",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Skills,
        name: "/skills",
        description: "List available skills, or run one",
        args: "list | run <name>",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Plugins,
        name: "/plugins",
        description: "List installed plugins and what each contributes",
        args: "",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Extensions,
        name: "/extensions",
        description: "Manage extensions (install, enable, disable, uninstall)",
        args: "",
        needs_args: false,
        group: Group::Agent,
    },
    SlashCommand {
        id: CommandId::Attach,
        name: ATTACH_COMMAND,
        description: "Attach a file to your next message",
        args: "<path>",
        needs_args: true,
        group: Group::Files,
    },
    SlashCommand {
        id: CommandId::Detach,
        name: "/detach",
        description: "Remove all staged attachments",
        args: "",
        needs_args: false,
        group: Group::Files,
    },
    SlashCommand {
        id: CommandId::Save,
        name: "/save",
        description: "Save the agent’s shared file(s) to disk",
        args: "[dir | file]",
        needs_args: false,
        group: Group::Files,
    },
    SlashCommand {
        id: CommandId::Diff,
        name: "/diff",
        description: "Show or hide the uncommitted changes beside the chat",
        args: "",
        needs_args: false,
        group: Group::Files,
    },
    SlashCommand {
        id: CommandId::Theme,
        name: "/theme",
        description: "Choose the colour theme, with a live preview",
        args: "",
        needs_args: false,
        group: Group::App,
    },
    SlashCommand {
        id: CommandId::Update,
        name: "/update",
        description: "Check for a newer Prism release and install it",
        args: "",
        needs_args: false,
        group: Group::App,
    },
    SlashCommand {
        id: CommandId::Feedback,
        name: "/feedback",
        description: "Send feedback to the Prism team or report a bug",
        args: "",
        needs_args: false,
        group: Group::App,
    },
    SlashCommand {
        id: CommandId::Help,
        name: "/help",
        description: "List all commands",
        args: "",
        needs_args: false,
        group: Group::App,
    },
    SlashCommand {
        id: CommandId::Exit,
        name: "/exit",
        description: "Shut down the TUI",
        args: "",
        needs_args: false,
        group: Group::App,
    },
];

pub fn find_exact(name: &str) -> Option<&'static SlashCommand> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// The commands that start with `prefix`, less the `hidden` ones.
pub fn filter_by_prefix(prefix: &str, hidden: &[CommandId]) -> Vec<&'static SlashCommand> {
    if !prefix.starts_with('/') {
        return Vec::new();
    }
    COMMANDS
        .iter()
        .filter(|c| c.name.starts_with(prefix) && !hidden.contains(&c.id))
        .collect()
}

/// A trimmed input line as its command word, its arguments split on whitespace,
/// and everything after the word with inner spaces kept.
pub fn parse_command_line(trimmed: &str) -> (String, Vec<String>, String) {
    let Some(first_space) = trimmed.find(char::is_whitespace) else {
        return (trimmed.to_string(), Vec::new(), String::new());
    };
    let head = trimmed[..first_space].to_string();
    let rest_start = first_space
        + trimmed[first_space..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    let raw_args = trimmed[rest_start..].trim().to_string();
    let args = if raw_args.is_empty() {
        Vec::new()
    } else {
        raw_args.split_whitespace().map(str::to_string).collect()
    };
    (head, args, raw_args)
}

/// What a command gets to work with.
pub struct CommandContext {
    pub ctx: Ctx,
    /// The content of the newest message in the chat, of any role.
    pub last_message_content: Option<String>,
    pub args: Vec<String>,
    pub raw_args: String,
    pub thread_id: Option<String>,
    /// The files of the latest turn that delivered any: the `/save` candidates.
    pub recent_attachments: Vec<AttachmentMeta>,
    pub staged_attachments: Vec<AttachmentMeta>,
    /// How many more files are uploading for the next message.
    pub uploading: usize,
    /// The commands this runtime does not offer, which `/help` leaves out.
    pub hidden: Vec<CommandId>,
}

impl CommandContext {
    fn open_panel(&self, id: PanelId) {
        self.ctx.send(AppEvent::OpenPanel(id));
    }
}

pub async fn run(id: CommandId, c: CommandContext) -> String {
    match id {
        CommandId::Copy => files::copy(&c).await,
        CommandId::Clear => conversation::clear(&c).await,
        CommandId::Context => conversation::context(&c).await,
        CommandId::Diff => {
            c.ctx.send(AppEvent::ToggleDiff);
            String::new()
        }
        CommandId::Feedback => {
            c.open_panel(PanelId::Feedback);
            String::new()
        }
        CommandId::Schedules => {
            c.open_panel(PanelId::Schedules);
            String::new()
        }
        CommandId::Webhooks => {
            c.open_panel(PanelId::Webhooks);
            String::new()
        }
        CommandId::Config => {
            c.open_panel(PanelId::Config);
            String::new()
        }
        CommandId::Extensions => {
            c.open_panel(PanelId::Extensions);
            String::new()
        }
        CommandId::Usage => usage::usage(&c).await,
        CommandId::AgentGuide => settings::agent_guide(&c).await,
        CommandId::Rename => settings::rename(&c).await,
        CommandId::Model => settings::model(&c).await,
        CommandId::HeartbeatModel => settings::run_model(&c, &settings::HEARTBEAT_MODEL).await,
        CommandId::CronModel => settings::run_model(&c, &settings::CRON_MODEL).await,
        CommandId::ModelMode => settings::model_mode(&c).await,
        CommandId::Heartbeat => heartbeat::heartbeat(&c).await,
        CommandId::Goal => goal::goal(&c).await,
        CommandId::Skills => catalog::skills(&c).await,
        CommandId::Plugins => catalog::plugins(&c).await,
        CommandId::Compact => session::compact(&c).await,
        CommandId::Attach => files::attach(&c),
        CommandId::Detach => files::detach(&c).await,
        CommandId::Save => files::save(&c).await,
        CommandId::Theme => {
            c.ctx.send(AppEvent::OpenThemePicker);
            String::new()
        }
        CommandId::Update => session::update(&c).await,
        CommandId::Help => COMMANDS
            .iter()
            .filter(|command| !c.hidden.contains(&command.id))
            .map(|c| {
                let args = if c.args.is_empty() {
                    String::new()
                } else {
                    format!(" {}", c.args)
                };
                format!("{}{args} — {}", c.name, c.description)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        CommandId::Exit => {
            c.ctx.send(AppEvent::Shutdown);
            "Shutting down…".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_command_line() {
        assert_eq!(
            parse_command_line("/rename My Agent"),
            (
                "/rename".into(),
                vec!["My".into(), "Agent".into()],
                "My Agent".into()
            )
        );
        assert_eq!(
            parse_command_line("/help"),
            ("/help".into(), vec![], String::new())
        );
        assert_eq!(
            parse_command_line("/goal   do  it "),
            (
                "/goal".into(),
                vec!["do".into(), "it".into()],
                "do  it".into()
            )
        );
    }

    #[test]
    fn filters_by_prefix() {
        let names: Vec<_> = filter_by_prefix("/he", &[])
            .iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, vec!["/heartbeat", "/heartbeat-model", "/help"]);
        assert!(filter_by_prefix("x", &[]).is_empty());
        assert_eq!(filter_by_prefix("/", &[]).len(), COMMANDS.len());
        let names: Vec<_> = filter_by_prefix("/c", &[CommandId::Clear])
            .iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, vec!["/copy", "/compact", "/context", "/config"]);
    }

    #[test]
    fn lists_the_groups_in_order_with_copy_first() {
        assert_eq!(COMMANDS[0].name, "/copy");
        let mut groups: Vec<Group> = COMMANDS.iter().map(|c| c.group).collect();
        groups.dedup();
        assert_eq!(
            groups,
            vec![
                Group::Conversation,
                Group::Automation,
                Group::Agent,
                Group::Files,
                Group::App
            ]
        );
    }
}
