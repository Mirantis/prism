//! `prism extension`: list, install, uninstall, enable and disable the runtime's
//! extensions, with no TUI. Exit 0 on success, 1 when the runtime refuses or
//! cannot be reached, 2 for a command line it cannot read.

use crate::api::{ApiClient, ApiError, ExtensionSummary};
use crate::config::load_config;
use crate::extension_source::read_extension;
use crate::term::ansi::drop_controls;

pub const USAGE: &str = "Usage: prism extension list
       prism extension install <file.wasm | https URL>
       prism extension uninstall <id>
       prism extension enable <id>
       prism extension disable <id>";

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    List,
    Install(String),
    Uninstall(String),
    Enable(String),
    Disable(String),
}

/// The arguments after `extension` as one action.
pub fn parse_action(args: &[String]) -> Result<Action, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => Ok(Action::List),
        ["install", source] => Ok(Action::Install(source.to_string())),
        ["uninstall", id] => Ok(Action::Uninstall(id.to_string())),
        ["enable", id] => Ok(Action::Enable(id.to_string())),
        ["disable", id] => Ok(Action::Disable(id.to_string())),
        _ => Err(USAGE.into()),
    }
}

pub async fn run_extension_command(args: &[String]) -> i32 {
    let action = match parse_action(args) {
        Ok(action) => action,
        Err(usage) => {
            eprintln!("{usage}");
            return 2;
        }
    };
    let http_url = load_config().http_url;
    let api = ApiClient::new(&http_url);
    let unreachable =
        || format!("prism-server is not reachable at {http_url}. Start it and try again.");
    let result = run(action, &api).await.map_err(|e| match e {
        Failure::Api(e) if e.status.is_none() => unreachable(),
        Failure::Api(e) => e.detail_or_message(),
        Failure::Local(message) => message,
    });
    match result {
        Ok(text) => {
            println!("{}", printable(&text));
            0
        }
        Err(message) => {
            eprintln!("{}", printable(&message));
            1
        }
    }
}

/// `text` without escape sequences or control characters, line by line: the
/// extension wrote parts of it, such as its version, its command names and its errors.
fn printable(text: &str) -> String {
    text.lines()
        .map(|line| drop_controls(line).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

enum Failure {
    Api(ApiError),
    Local(String),
}

impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        Failure::Api(e)
    }
}

async fn run(action: Action, api: &ApiClient) -> Result<String, Failure> {
    match action {
        Action::List => Ok(format_list(&api.list_extensions().await?)),
        Action::Install(source) => {
            let wasm = read_extension(&source).await.map_err(Failure::Local)?;
            Ok(outcome("Installed", &api.install_extension(wasm).await?))
        }
        Action::Uninstall(id) => {
            api.uninstall_extension(&id).await?;
            Ok(format!("Uninstalled {id}"))
        }
        Action::Enable(id) => {
            let listed = api.list_extensions().await?;
            let Some(seen) = listed.iter().find(|e| e.id == id) else {
                return Err(Failure::Local(format!("No extension with id `{id}`.")));
            };
            let enabled = api.enable_extension(&id, &seen.access).await?;
            Ok(enabled_outcome(&enabled, seen))
        }
        Action::Disable(id) => {
            api.disable_extension(&id).await?;
            Ok(format!("Disabled {id}"))
        }
    }
}

/// `Installed hello-command 0.1.0 (loaded)`, with the reason when it failed to load.
pub fn outcome(verb: &str, e: &ExtensionSummary) -> String {
    let status = match &e.error {
        Some(error) => format!("{}: {error}", e.status_label()),
        None => e.status_label(),
    };
    format!("{verb} {} {} ({status})", e.id, e.version)
}

/// The outcome of an enable, with the access the owner approved in `seen` on
/// the lines under it.
pub fn enabled_outcome(enabled: &ExtensionSummary, seen: &ExtensionSummary) -> String {
    let mut lines = vec![outcome("Enabled", enabled)];
    lines.extend(seen.access_lines().iter().map(|l| format!("  {l}")));
    lines.join("\n")
}

/// The extensions as aligned columns, each failure's reason on the line under it.
pub fn format_list(extensions: &[ExtensionSummary]) -> String {
    if extensions.is_empty() {
        return "No extensions installed.".into();
    }
    let rows: Vec<[String; 4]> = extensions
        .iter()
        .map(|e| {
            [
                e.id.clone(),
                e.version.clone(),
                e.status_label(),
                e.provides(),
            ]
        })
        .collect();
    let header = ["ID", "VERSION", "STATUS", "PROVIDES"].map(String::from);
    let widths: Vec<usize> = (0..3)
        .map(|i| {
            rows.iter()
                .chain([&header])
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |r: &[String; 4]| {
        let mut out = String::new();
        for (cell, width) in r.iter().zip(&widths) {
            out.push_str(&format!("{cell:<width$}  "));
        }
        out.push_str(&r[3]);
        out.trim_end().to_string()
    };
    let mut lines = vec![line(&header)];
    for (row, e) in rows.iter().zip(extensions) {
        lines.push(line(row));
        if let Some(error) = &e.error {
            lines.push(format!("  ! {error}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_an_extensions_text_without_escape_sequences() {
        let text = "Installed hello 0.1.0\x1b]52;c;aGk=\x07 (loaded)\n/hello\x1b[2J";
        assert_eq!(printable(text), "Installed hello 0.1.0 (loaded)\n/hello");
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    fn extension(id: &str, status: &str, commands: &[&str]) -> ExtensionSummary {
        ExtensionSummary {
            id: id.into(),
            name: id.into(),
            version: "0.1.0".into(),
            description: None,
            author: "Example Author".into(),
            license: "Apache-2.0".into(),
            source: None,
            hosts: Vec::new(),
            env: Vec::new(),
            access: String::new(),
            enabled: status != "disabled",
            development: false,
            status: status.into(),
            error: None,
            commands: commands.iter().map(|c| c.to_string()).collect(),
            llm_providers: Vec::new(),
            embedding_providers: Vec::new(),
            realtime_providers: Vec::new(),
        }
    }

    #[test]
    fn parses_each_action() {
        assert_eq!(parse_action(&args(&["list"])), Ok(Action::List));
        assert_eq!(
            parse_action(&args(&["install", "x.wasm"])),
            Ok(Action::Install("x.wasm".into()))
        );
        assert_eq!(
            parse_action(&args(&["uninstall", "hello-command"])),
            Ok(Action::Uninstall("hello-command".into()))
        );
        assert_eq!(
            parse_action(&args(&["enable", "a"])),
            Ok(Action::Enable("a".into()))
        );
        assert_eq!(
            parse_action(&args(&["disable", "a"])),
            Ok(Action::Disable("a".into()))
        );
    }

    #[test]
    fn a_wrong_command_line_gets_the_usage() {
        for words in [&[][..], &["install"], &["list", "x"], &["remove", "a"]] {
            assert_eq!(parse_action(&args(words)), Err(USAGE.into()), "{words:?}");
        }
    }

    #[test]
    fn lists_aligned_columns_with_the_reasons() {
        let mut broken = extension("openai-chat", "failed", &[]);
        broken.llm_providers = vec!["openai-compatible".into()];
        broken.error = Some("OPENAI_COMPATIBLE_BASE_URL is not set".into());
        let list = format_list(&[
            extension("hello-command", "loaded", &["hello", "hi"]),
            broken,
        ]);
        assert_eq!(
            list,
            "ID             VERSION  STATUS  PROVIDES\n\
             hello-command  0.1.0    loaded  /hello, /hi\n\
             openai-chat    0.1.0    failed  llm: openai-compatible\n\
             \x20 ! OPENAI_COMPATIBLE_BASE_URL is not set"
        );
        assert_eq!(format_list(&[]), "No extensions installed.");
    }

    #[test]
    fn an_enable_lists_the_access_it_approved() {
        let mut seen = extension("hello-command", "disabled", &["hello"]);
        seen.hosts = vec!["api.example.com".into()];
        seen.env = vec![("KEY".into(), true), ("REGION".into(), false)];
        let enabled = extension("hello-command", "loaded", &["hello"]);
        assert_eq!(
            enabled_outcome(&enabled, &seen),
            "Enabled hello-command 0.1.0 (loaded)\n\
             \x20 hosts: api.example.com\n\
             \x20 env: KEY (set), REGION (not set)"
        );
        let plain = extension("hello-command", "disabled", &["hello"]);
        assert_eq!(
            enabled_outcome(&enabled, &plain),
            "Enabled hello-command 0.1.0 (loaded)"
        );
    }

    #[test]
    fn reports_the_outcome_with_its_status() {
        let mut e = extension("hello-command", "loaded", &["hello"]);
        assert_eq!(
            outcome("Installed", &e),
            "Installed hello-command 0.1.0 (loaded)"
        );
        e.status = "failed".into();
        e.error = Some("not a component".into());
        assert_eq!(
            outcome("Installed", &e),
            "Installed hello-command 0.1.0 (failed: not a component)"
        );
    }
}
