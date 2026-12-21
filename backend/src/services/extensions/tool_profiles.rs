//! The portable shape of a tool call that the `before-tool` and `after-tool` hooks
//! receive: the tool profiles of Agent Plugins 1.1.0. A hook written for a profile
//! reads a shell command or a file path without knowing Prism's tool names. A tool
//! declares the profile of its calls in its metadata, where it is defined, as an MCP
//! tool's metadata names its server's tool.

use serde_json::{Map, Value, json};

use crate::ai::JsonObject;
use crate::lib::execution_environments::workspace::resolve_workspace;
use crate::tools::shell::workspace::resolve_path;

/// The key of a tool's metadata that names the profile its calls take.
const PROFILE_KEY: &str = "profile";

/// A profile a tool declares. The tool takes the profile's input under the same
/// name: `command`, `path` or `url`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredProfile {
    Shell,
    FileRead,
    FileWrite,
    FileEdit,
    WebFetch,
}

impl DeclaredProfile {
    const ALL: [DeclaredProfile; 5] = [
        DeclaredProfile::Shell,
        DeclaredProfile::FileRead,
        DeclaredProfile::FileWrite,
        DeclaredProfile::FileEdit,
        DeclaredProfile::WebFetch,
    ];

    fn as_str(self) -> &'static str {
        match self {
            DeclaredProfile::Shell => "shell",
            DeclaredProfile::FileRead => "file.read",
            DeclaredProfile::FileWrite => "file.write",
            DeclaredProfile::FileEdit => "file.edit",
            DeclaredProfile::WebFetch => "web.fetch",
        }
    }

    /// The metadata of a tool whose calls take this profile.
    pub fn metadata(self) -> Option<JsonObject> {
        Some(JsonObject::from_iter([(
            PROFILE_KEY.to_string(),
            Value::String(self.as_str().to_string()),
        )]))
    }

    /// The profile a tool's `metadata` declares.
    fn of(metadata: &JsonObject) -> Option<Self> {
        let name = metadata.get(PROFILE_KEY)?.as_str()?;
        Self::ALL
            .into_iter()
            .find(|profile| profile.as_str() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileName {
    Mcp,
    Shell,
    FileRead,
    FileModify,
    WebFetch,
}

impl ProfileName {
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileName::Mcp => "mcp",
            ProfileName::Shell => "shell",
            ProfileName::FileRead => "file.read",
            ProfileName::FileModify => "file.modify",
            ProfileName::WebFetch => "web.fetch",
        }
    }
}

/// A call in its portable shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: ProfileName,
    pub input: Value,
}

/// The profile of a call to a tool with `metadata`, when the tool has one. A path is
/// absolute, resolved from `workspace_root` as the file tools resolve it.
pub fn profile_of(
    metadata: Option<&JsonObject>,
    input: &Value,
    workspace_root: Option<&str>,
) -> Option<Profile> {
    let metadata = metadata?;
    if let Some(mcp_name) = metadata.get("toolName").and_then(Value::as_str) {
        let arguments = match input {
            Value::Object(_) => input.clone(),
            _ => Value::Object(Map::new()),
        };
        return Some(Profile {
            name: ProfileName::Mcp,
            input: json!({ "name": mcp_name, "arguments": arguments }),
        });
    }
    let text = |field: &str| input.get(field).and_then(Value::as_str);
    let path = |field: &str| {
        text(field).map(|path| resolve_path(&resolve_workspace(workspace_root), path))
    };
    let (name, input) = match DeclaredProfile::of(metadata)? {
        DeclaredProfile::Shell => (ProfileName::Shell, json!({ "command": text("command")? })),
        DeclaredProfile::FileRead => (ProfileName::FileRead, json!({ "path": path("path")? })),
        DeclaredProfile::FileWrite => (
            ProfileName::FileModify,
            json!({ "operations": [{ "kind": "write", "path": path("path")? }] }),
        ),
        DeclaredProfile::FileEdit => (
            ProfileName::FileModify,
            json!({ "operations": [{ "kind": "edit", "path": path("path")? }] }),
        ),
        DeclaredProfile::WebFetch => (ProfileName::WebFetch, json!({ "url": text("url")? })),
    };
    Some(Profile { name, input })
}

/// The result of a call in the shape of its profile, or `None` when the output
/// lacks a value the shape requires: a `web_fetch` result has no HTTP status.
pub fn profile_result(name: ProfileName, output: Result<&Value, &str>) -> Option<Value> {
    match (name, output) {
        (ProfileName::Mcp, Ok(result)) => Some((*result).clone()),
        (ProfileName::Mcp, Err(message)) => Some(json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        })),
        (ProfileName::Shell, Ok(result)) => {
            let stream = |field: &str| result.get(field).and_then(Value::as_str).unwrap_or("");
            Some(json!({
                "output": format!("{}{}", stream("stdout"), stream("stderr")),
                "exit_code": result.get("exitCode")?.as_i64()?,
            }))
        }
        (ProfileName::FileRead, Ok(result)) => match result.get("content") {
            Some(Value::String(text)) => {
                Some(json!({ "content": [{ "type": "text", "text": text }] }))
            }
            _ => error_of(result),
        },
        (ProfileName::FileModify, Ok(result)) => {
            error_of(result).or_else(|| Some(Value::Object(Map::new())))
        }
        (ProfileName::FileRead | ProfileName::FileModify, Err(message)) => {
            Some(json!({ "error": message }))
        }
        (ProfileName::Shell | ProfileName::WebFetch, _) => None,
    }
}

fn error_of(result: &Value) -> Option<Value> {
    Some(json!({ "error": result.get("error")?.as_str()? }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The model calls an MCP tool by a name `lib/tool_names.rs` may shorten; the
    /// profile names it as its server does.
    #[test]
    fn an_mcp_call_names_the_servers_own_tool() {
        let mut metadata = Map::new();
        metadata.insert("clientName".into(), json!("github"));
        metadata.insert("toolName".into(), json!("create_pull_request"));
        let profile = profile_of(Some(&metadata), &json!({ "title": "Fix" }), None).unwrap();
        assert_eq!(profile.name, ProfileName::Mcp);
        assert_eq!(
            profile.input,
            json!({ "name": "create_pull_request", "arguments": { "title": "Fix" } })
        );
    }

    #[test]
    fn a_file_path_is_resolved_from_the_workspace() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().to_string_lossy().into_owned();
        let input = json!({ "path": "src/main.rs", "old_string": "a", "new_string": "b" });
        let metadata = DeclaredProfile::FileEdit.metadata();
        let profile = profile_of(metadata.as_ref(), &input, Some(&root)).unwrap();
        assert_eq!(profile.name, ProfileName::FileModify);
        assert_eq!(
            profile.input,
            json!({ "operations": [{ "kind": "edit", "path": format!("{root}/src/main.rs") }] })
        );
    }

    #[test]
    fn a_shell_command_keeps_its_text_and_a_tool_without_a_shape_has_none() {
        let metadata = DeclaredProfile::Shell.metadata();
        let input = json!({ "command": "npm test", "workdir": "web" });
        let profile = profile_of(metadata.as_ref(), &input, None).unwrap();
        assert_eq!(profile.input, json!({ "command": "npm test" }));
        assert_eq!(profile_of(None, &json!({}), None), None);
    }

    /// Every tool that runs a command declares the `shell` profile where it is
    /// defined, so a hook written for that shape sees each of them.
    #[test]
    fn every_command_tool_declares_the_shell_profile() {
        let tools = crate::tools::shell::get_shell_tools(
            Some("/workspace"),
            None,
            Some(crate::services::task_notification_service::TaskNotificationTarget::default()),
        );
        for name in ["shell_exec", "shell_spawn", "monitor"] {
            let profile = profile_of(
                tools[name].metadata.as_ref(),
                &json!({ "command": "make" }),
                None,
            );
            assert_eq!(
                profile.map(|profile| profile.name),
                Some(ProfileName::Shell),
                "{name}"
            );
        }
    }

    #[test]
    fn a_shell_result_joins_its_streams_and_keeps_the_exit_code() {
        let output = json!({ "stdout": "ok\n", "stderr": "warn\n", "exitCode": 1 });
        assert_eq!(
            profile_result(ProfileName::Shell, Ok(&output)),
            Some(json!({ "output": "ok\nwarn\n", "exit_code": 1 }))
        );
    }

    #[test]
    fn file_results_take_the_portable_shape() {
        assert_eq!(
            profile_result(ProfileName::FileRead, Ok(&json!({ "content": "notes" }))),
            Some(json!({ "content": [{ "type": "text", "text": "notes" }] }))
        );
        assert_eq!(
            profile_result(ProfileName::FileModify, Ok(&json!({ "ok": true }))),
            Some(json!({}))
        );
        assert_eq!(
            profile_result(ProfileName::FileModify, Ok(&json!({ "error": "no match" }))),
            Some(json!({ "error": "no match" }))
        );
        assert_eq!(
            profile_result(ProfileName::WebFetch, Ok(&json!("page text"))),
            None
        );
    }
}
