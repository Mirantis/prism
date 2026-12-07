//! The slash commands that extensions provide: listed after the built-ins and
//! run on the runtime.

use super::{CommandId, Group, SlashCommand, filter_by_prefix, find_exact};
use crate::api::{ApiClient, ApiResult, CommandRun, ExtensionCommand};
use crate::ui::command_popup::PopupItem;

impl From<&SlashCommand> for PopupItem {
    fn from(c: &SlashCommand) -> Self {
        PopupItem {
            name: c.name.into(),
            description: c.description.into(),
            args: c.args.into(),
            group: Some(c.group.title()),
            needs_args: c.needs_args,
        }
    }
}

/// The built-ins that start with `prefix`, less the `hidden` ones, then the extension
/// commands that do. An extension command with a built-in's name is left out. When
/// `prefix` is an extension command's full name, the extension commands come first,
/// so that command is the highlighted row and Enter runs it rather than completing
/// a longer built-in name (`/web` and `/webhooks`).
pub fn list_commands(
    prefix: &str,
    extensions: &[ExtensionCommand],
    hidden: &[CommandId],
) -> Vec<PopupItem> {
    let built_ins: Vec<PopupItem> = filter_by_prefix(prefix, hidden)
        .into_iter()
        .map(PopupItem::from)
        .collect();
    if !prefix.starts_with('/') {
        return built_ins;
    }
    let mut extension_rows: Vec<PopupItem> = extensions
        .iter()
        .map(|e| (format!("/{}", e.name), e))
        .filter(|(name, _)| name.starts_with(prefix) && find_exact(name).is_none())
        .map(|(name, e)| PopupItem {
            name,
            description: e.description.clone(),
            args: e.argument_hint.clone().unwrap_or_default(),
            group: Some(Group::Extensions.title()),
            // The argument hint may name an optional argument, so Enter on
            // the full name runs the command.
            needs_args: false,
        })
        .collect();
    let Some(exact) = extension_rows.iter().position(|e| e.name == prefix) else {
        let mut listed = built_ins;
        listed.extend(extension_rows);
        return listed;
    };
    // The exact name first, then the rest of the group, then the built-ins.
    let row = extension_rows.remove(exact);
    extension_rows.insert(0, row);
    extension_rows.extend(built_ins);
    extension_rows
}

/// The extension command `head` names, unless a built-in has that name.
pub fn find_extension<'a>(
    head: &str,
    extensions: &'a [ExtensionCommand],
) -> Option<&'a ExtensionCommand> {
    if find_exact(head).is_some() {
        return None;
    }
    let name = head.strip_prefix('/')?;
    extensions.iter().find(|e| e.name == name)
}

/// Where a submitted `/name …` draft that names no built-in goes.
#[derive(Debug, PartialEq)]
pub enum SlashTarget<'a> {
    Extension(&'a ExtensionCommand),
    /// Read the extension commands again before deciding.
    Discover,
    Chat,
}

/// Resolve `head` against the extension commands. Only a list read after the
/// draft was submitted (`discovered`) can send an unknown name to the chat.
pub fn resolve_slash<'a>(
    head: &str,
    extensions: &'a [ExtensionCommand],
    discovered: bool,
) -> SlashTarget<'a> {
    if let Some(command) = find_extension(head, extensions) {
        return SlashTarget::Extension(command);
    }
    if discovered {
        SlashTarget::Chat
    } else {
        SlashTarget::Discover
    }
}

/// Run an extension command and return the line the chat shows.
pub async fn run_extension(
    api: &ApiClient,
    name: &str,
    arguments: &str,
    thread_id: Option<&str>,
) -> String {
    shown_line(api.run_extension_command(name, arguments, thread_id).await)
}

/// The reply or the error. Nothing for a turn, which streams over the chat socket,
/// and nothing for a blank reply, which a command gives after it posted a UI itself.
fn shown_line(run: ApiResult<CommandRun>) -> String {
    match run {
        Ok(CommandRun::Reply(text)) if text.trim().is_empty() => String::new(),
        Ok(CommandRun::Reply(text)) => text,
        Ok(CommandRun::Prompt) => String::new(),
        Err(e) => e.detail_or_message(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMANDS;

    fn command(name: &str) -> ExtensionCommand {
        ExtensionCommand {
            name: name.into(),
            description: format!("{name} from an extension"),
            argument_hint: Some("<name>".into()),
        }
    }

    #[test]
    fn lists_extension_commands_after_the_built_ins() {
        let extensions = [command("hello"), command("hello-agent")];
        let names: Vec<String> = list_commands("/he", &extensions, &[])
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(
            names,
            vec![
                "/heartbeat",
                "/heartbeat-model",
                "/help",
                "/hello",
                "/hello-agent"
            ]
        );
        let all = list_commands("/", &extensions, &[]);
        assert_eq!(all.len(), COMMANDS.len() + 2);
        let hello = all.iter().find(|c| c.name == "/hello").unwrap();
        assert_eq!(hello.group, Some("Extensions"));
        assert_eq!(hello.args, "<name>");
    }

    /// Whether Enter on `draft` completes the first listed row instead of running.
    fn enter_completes(draft: &str, extensions: &[ExtensionCommand]) -> bool {
        list_commands(draft, extensions, &[])
            .first()
            .unwrap_or_else(|| panic!("nothing listed for {draft}"))
            .completes_on_enter(draft)
    }

    #[test]
    fn enter_runs_a_full_name_unless_the_command_needs_an_argument() {
        let extensions = [command("hello")];
        // A partial name completes to the highlighted row.
        assert!(enter_completes("/cop", &extensions));
        assert!(enter_completes("/hea", &extensions));
        assert!(enter_completes("/hell", &extensions));
        // A full name runs when the command works without an argument,
        // including one whose arguments are optional.
        assert!(!enter_completes("/copy", &extensions));
        assert!(!enter_completes("/goal", &extensions));
        assert!(!enter_completes("/save", &extensions));
        // A full name completes when the command needs an argument.
        for name in ["/heartbeat", "/model", "/rename", "/attach"] {
            assert!(enter_completes(name, &extensions), "{name}");
        }
        // An extension command runs on its full name, even with an argument hint.
        let hello = list_commands("/hello", &extensions, &[]);
        assert_eq!(hello[0].args, "<name>");
        assert!(!hello[0].needs_args);
        assert!(!enter_completes("/hello", &extensions));
    }

    #[test]
    fn an_exact_name_is_the_highlighted_row() {
        // An extension command whose name starts a built-in's name runs on Enter
        // instead of completing to the built-in.
        let extensions = [command("web"), command("web-search"), command("plugin")];
        let names: Vec<String> = list_commands("/web", &extensions, &[])
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, vec!["/web", "/web-search", "/webhooks"]);
        assert!(!enter_completes("/web", &extensions));
        assert!(!enter_completes("/plugin", &extensions));
        // A partial name keeps the built-ins first.
        assert_eq!(list_commands("/we", &extensions, &[])[0].name, "/webhooks");
        // Every built-in is the first row for its own full name, so Enter on
        // `/model` or `/heartbeat` decides on that command, not `/model-mode`.
        for c in COMMANDS {
            assert_eq!(list_commands(c.name, &extensions, &[])[0].name, c.name);
        }
    }

    #[test]
    fn every_built_in_carries_its_needs_args_flag_into_the_popup() {
        for c in COMMANDS {
            let item = PopupItem::from(c);
            assert_eq!(item.needs_args, c.needs_args, "{}", c.name);
        }
    }

    #[test]
    fn an_unknown_name_waits_for_discovery_before_it_goes_to_the_chat() {
        let stale: [ExtensionCommand; 0] = [];
        assert_eq!(
            resolve_slash("/hello", &stale, false),
            SlashTarget::Discover
        );
        let discovered = [command("hello")];
        assert_eq!(
            resolve_slash("/hello", &discovered, true),
            SlashTarget::Extension(&discovered[0])
        );
        assert_eq!(
            resolve_slash("/hello", &discovered, false),
            SlashTarget::Extension(&discovered[0])
        );
        assert_eq!(
            resolve_slash("/tmp/notes", &discovered, false),
            SlashTarget::Discover
        );
        assert_eq!(
            resolve_slash("/tmp/notes", &discovered, true),
            SlashTarget::Chat
        );
    }

    #[test]
    fn shows_a_reply_and_nothing_for_a_blank_one_or_a_turn() {
        let reply = |text: &str| shown_line(Ok(CommandRun::Reply(text.into())));
        assert_eq!(reply("Hello, Ada!"), "Hello, Ada!");
        assert_eq!(reply(""), "");
        assert_eq!(reply(" \n\t"), "");
        assert_eq!(shown_line(Ok(CommandRun::Prompt)), "");
    }

    #[test]
    fn leaves_out_an_extension_command_named_like_a_built_in() {
        let extensions = [command("help"), command("hello")];
        let listed = list_commands("/hel", &extensions, &[]);
        let names: Vec<&str> = listed.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["/help", "/hello"]);
        assert_eq!(listed[0].group, Some("App"));
        assert!(find_extension("/help", &extensions).is_none());
        assert_eq!(
            find_extension("/hello", &extensions).map(|e| e.name.as_str()),
            Some("hello")
        );
        assert!(find_extension("/nope", &extensions).is_none());
        assert!(list_commands("hel", &extensions, &[]).is_empty());
    }
}
