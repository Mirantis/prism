//! Agent Plugins `hooks.json` parsing and validation (spec §7.3.1 and §7.3.2).
//!
//! Pure, like `plugin_mcp_config`: no process starts here. The failure model is
//! graduated. An unusable file disables the plugin's hooks alone; an event member
//! that is not one of the five, or not a non-empty array, is skipped; and a
//! handler that breaks the closed handler schema is skipped while its siblings
//! load.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::services::plugin_catalog_service::PluginSpec;
use crate::services::plugin_launch::{
    PluginDirs, expand, is_extensions_object, is_string_array, resolve_command, unknown_fields,
};

const TOP_LEVEL_FIELDS: [&str; 2] = ["$schema", "hooks"];
const HANDLER_FIELDS: [&str; 3] = ["command", "args", "extensions"];

/// A point in the agent loop where a plugin's handlers run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HookEvent {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    Stop,
}

impl HookEvent {
    pub const ALL: [HookEvent; 5] = [
        HookEvent::SessionStart,
        HookEvent::UserPromptSubmit,
        HookEvent::PreToolUse,
        HookEvent::PostToolUse,
        HookEvent::Stop,
    ];

    /// The name `hooks.json` and the event input use.
    pub fn as_str(self) -> &'static str {
        match self {
            HookEvent::SessionStart => "SessionStart",
            HookEvent::UserPromptSubmit => "UserPromptSubmit",
            HookEvent::PreToolUse => "PreToolUse",
            HookEvent::PostToolUse => "PostToolUse",
            HookEvent::Stop => "Stop",
        }
    }
}

/// One handler a plugin's `hooks.json` declares, ready to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookHandler {
    pub event: HookEvent,
    /// `command` as written, which names the handler to its author.
    pub written: String,
    /// The program started: a bare name found on `PATH`, or an absolute path inside
    /// the plugin.
    pub command: String,
    /// With `${PLUGIN_ROOT}` and `${PLUGIN_DATA}` expanded.
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HooksParseResult {
    pub handlers: Vec<HookHandler>,
    /// Each skipped member or handler, and why.
    pub warnings: Vec<String>,
}

/// Parse one plugin's `hooks.json` for a plugin that targets `spec`.
///
/// `Err` is why the file is unusable, so the plugin loads no hooks: it is not
/// a JSON object, it has a field other than `$schema` and `hooks`, its `$schema`
/// is not the hooks schema of the plugin's version, or `hooks` is not an object.
/// Events are read in the order the spec lists them.
pub fn parse_hooks_json(
    raw: &str,
    spec: PluginSpec,
    dirs: &PluginDirs,
) -> Result<HooksParseResult, String> {
    let Some(expected) = spec.hooks_schema() else {
        return Err(format!(
            "hooks.json needs plugin.json to target Agent Plugins 1.1.0 or later; it targets {}",
            spec.version()
        ));
    };
    let parsed: Value =
        serde_json::from_str(raw).map_err(|err| format!("hooks.json is not valid JSON ({err})"))?;
    let Value::Object(parsed) = parsed else {
        return Err("hooks.json must contain a JSON object".to_string());
    };
    let unknown = unknown_fields(&parsed, &TOP_LEVEL_FIELDS);
    if !unknown.is_empty() {
        return Err(format!(
            "hooks.json has unsupported field(s) {} (allowed: {})",
            unknown.join(", "),
            TOP_LEVEL_FIELDS.join(", ")
        ));
    }
    match parsed.get("$schema") {
        Some(Value::String(schema)) if *schema == expected => {}
        Some(Value::String(schema)) => {
            return Err(format!(
                "hooks.json declares \"{schema}\", but plugin.json targets Agent Plugins {}, whose hooks schema is \"{expected}\"",
                spec.version()
            ));
        }
        _ => return Err(format!("hooks.json needs \"$schema\": \"{expected}\"")),
    }
    let Some(Value::Object(members)) = parsed.get("hooks") else {
        return Err("hooks.json \"hooks\" must be an object".to_string());
    };

    let mut handlers = Vec::new();
    let mut warnings = Vec::new();
    for name in unknown_fields(members, &HookEvent::ALL.map(HookEvent::as_str)) {
        warnings.push(format!(
            "hooks.json: skipping \"{name}\", which is not an Agent Plugins hook event"
        ));
    }
    for event in HookEvent::ALL {
        let Some(member) = members.get(event.as_str()) else {
            continue;
        };
        let entries = match member {
            Value::Array(entries) if !entries.is_empty() => entries,
            _ => {
                warnings.push(format!(
                    "hooks.json: skipping \"{}\": it must be a non-empty array of handlers",
                    event.as_str()
                ));
                continue;
            }
        };
        for (index, entry) in entries.iter().enumerate() {
            match resolve_handler(event, entry, dirs) {
                Ok(handler) => handlers.push(handler),
                Err(reason) => warnings.push(format!(
                    "hooks.json: skipping handler {} of \"{}\": {reason}",
                    index + 1,
                    event.as_str()
                )),
            }
        }
    }
    Ok(HooksParseResult { handlers, warnings })
}

/// One handler: a closed object with a single-token `command`, string `args` and
/// an `extensions` object whose namespaces are never read.
fn resolve_handler(
    event: HookEvent,
    entry: &Value,
    dirs: &PluginDirs,
) -> Result<HookHandler, String> {
    let Value::Object(entry) = entry else {
        return Err("it must be an object".to_string());
    };
    let unknown = unknown_fields(entry, &HANDLER_FIELDS);
    if !unknown.is_empty() {
        return Err(format!(
            "unsupported field(s) {} (allowed: {})",
            unknown.join(", "),
            HANDLER_FIELDS.join(", ")
        ));
    }
    let written = match entry.get("command") {
        Some(Value::String(command)) if !command.is_empty() => command,
        _ => return Err("\"command\" must be a non-empty string".to_string()),
    };
    let command =
        resolve_command(written, dirs.root).map_err(|reason| format!("\"command\" {reason}"))?;
    let args = string_args(entry, dirs)?;
    if entry
        .get("extensions")
        .is_some_and(|extensions| !is_extensions_object(extensions))
    {
        return Err("\"extensions\" must be an object of objects".to_string());
    }
    Ok(HookHandler {
        event,
        written: written.clone(),
        command,
        args,
    })
}

fn string_args(entry: &Map<String, Value>, dirs: &PluginDirs) -> Result<Vec<String>, String> {
    let Some(args) = entry.get("args") else {
        return Ok(Vec::new());
    };
    if !is_string_array(args) {
        return Err("\"args\" must be an array of strings".to_string());
    }
    Ok(args
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|arg| expand(arg, dirs))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ROOT: &str = "/tmp/prism-plugins/guard";
    const DATA: &str = "/tmp/prism-plugin-data/guard";
    const SCHEMA: &str = "https://agent-plugins.org/schemas/1.1.0/hooks.schema.json";

    fn dirs() -> PluginDirs<'static> {
        PluginDirs {
            root: ROOT,
            data: DATA,
        }
    }

    fn parse(hooks: Value) -> Result<HooksParseResult, String> {
        let raw = json!({ "$schema": SCHEMA, "hooks": hooks }).to_string();
        parse_hooks_json(&raw, PluginSpec::V1_1_0, &dirs())
    }

    /// The example of spec §7.3.1.
    #[test]
    fn reads_the_spec_example_with_its_placeholders_expanded() {
        let result = parse(json!({
            "SessionStart": [{ "command": "./hooks/load-session-context" }],
            "PreToolUse": [{
                "command": "./hooks/check-tool-policy",
                "args": ["--policy", "${PLUGIN_ROOT}/config/tool-policy.json", "--state-dir", "${PLUGIN_DATA}/tool-policy"],
            }],
            "Stop": [{ "command": "node", "extensions": { "com.example.client": { "setting": true } } }],
        }))
        .unwrap();
        assert_eq!(result.warnings, Vec::<String>::new());
        assert_eq!(
            result.handlers,
            vec![
                HookHandler {
                    event: HookEvent::SessionStart,
                    written: "./hooks/load-session-context".into(),
                    command: format!("{ROOT}/hooks/load-session-context"),
                    args: vec![],
                },
                HookHandler {
                    event: HookEvent::PreToolUse,
                    written: "./hooks/check-tool-policy".into(),
                    command: format!("{ROOT}/hooks/check-tool-policy"),
                    args: vec![
                        "--policy".into(),
                        format!("{ROOT}/config/tool-policy.json"),
                        "--state-dir".into(),
                        format!("{DATA}/tool-policy"),
                    ],
                },
                HookHandler {
                    event: HookEvent::Stop,
                    written: "node".into(),
                    command: "node".into(),
                    args: vec![],
                },
            ]
        );
    }

    #[test]
    fn skips_an_unknown_event_and_a_bad_handler_while_the_rest_load() {
        let result = parse(json!({
            "Notification": [{ "command": "./hooks/notify" }],
            "PostToolUse": [],
            "PreToolUse": [
                { "matcher": "Bash", "hooks": [{ "type": "command", "command": "./check" }] },
                { "command": "npx -y checker" },
                { "command": "../outside" },
                { "command": "./hooks/ok", "args": [1] },
                { "command": "./hooks/ok", "extensions": { "com.example": true } },
                { "command": "./hooks/ok" },
            ],
        }))
        .unwrap();
        assert_eq!(result.handlers.len(), 1);
        assert_eq!(result.handlers[0].command, format!("{ROOT}/hooks/ok"));
        assert_eq!(
            result.warnings,
            vec![
                "hooks.json: skipping \"Notification\", which is not an Agent Plugins hook event",
                "hooks.json: skipping handler 1 of \"PreToolUse\": unsupported field(s) hooks, matcher (allowed: command, args, extensions)",
                "hooks.json: skipping handler 2 of \"PreToolUse\": \"command\" must be a single token — put arguments in \"args\"",
                "hooks.json: skipping handler 3 of \"PreToolUse\": \"command\" must be a bare executable name or begin with \"./\"",
                "hooks.json: skipping handler 4 of \"PreToolUse\": \"args\" must be an array of strings",
                "hooks.json: skipping handler 5 of \"PreToolUse\": \"extensions\" must be an object of objects",
                "hooks.json: skipping \"PostToolUse\": it must be a non-empty array of handlers",
            ]
        );
    }

    #[test]
    fn refuses_a_command_that_leaves_the_plugin() {
        let result = parse(json!({ "Stop": [{ "command": "./../../bin/sh" }] })).unwrap();
        assert_eq!(
            result.warnings,
            vec![
                "hooks.json: skipping handler 1 of \"Stop\": \"command\" escapes the plugin directory"
            ]
        );
    }

    #[test]
    fn disables_the_hooks_of_an_unusable_file() {
        let parse_raw = |raw: &str, spec| parse_hooks_json(raw, spec, &dirs()).unwrap_err();
        assert_eq!(
            parse_raw(&json!({ "hooks": {} }).to_string(), PluginSpec::V1_1_0),
            format!("hooks.json needs \"$schema\": \"{SCHEMA}\"")
        );
        assert_eq!(
            parse_raw(
                &json!({ "$schema": SCHEMA, "hooks": {}, "version": 1 }).to_string(),
                PluginSpec::V1_1_0
            ),
            "hooks.json has unsupported field(s) version (allowed: $schema, hooks)"
        );
        assert_eq!(
            parse_raw(
                &json!({ "$schema": "https://agent-plugins.org/schemas/1.2.0/hooks.schema.json", "hooks": {} }).to_string(),
                PluginSpec::V1_1_0
            ),
            format!("hooks.json declares \"https://agent-plugins.org/schemas/1.2.0/hooks.schema.json\", but plugin.json targets Agent Plugins 1.1.0, whose hooks schema is \"{SCHEMA}\"")
        );
        assert_eq!(
            parse_raw(
                &json!({ "$schema": SCHEMA, "hooks": [] }).to_string(),
                PluginSpec::V1_1_0
            ),
            "hooks.json \"hooks\" must be an object"
        );
        assert_eq!(
            parse_raw("[]", PluginSpec::V1_1_0),
            "hooks.json must contain a JSON object"
        );
    }

    /// Hooks came in 1.1.0, so a 1.0.0 plugin's `hooks.json` targets another
    /// version than its manifest (§10.1).
    #[test]
    fn a_plugin_that_targets_1_0_0_loads_no_hooks() {
        let raw = json!({ "$schema": SCHEMA, "hooks": { "Stop": [{ "command": "./stop" }] } });
        assert_eq!(
            parse_hooks_json(&raw.to_string(), PluginSpec::V1_0_0, &dirs()).unwrap_err(),
            "hooks.json needs plugin.json to target Agent Plugins 1.1.0 or later; it targets 1.0.0"
        );
    }

    #[test]
    fn an_empty_hooks_object_is_valid() {
        let result = parse(json!({})).unwrap();
        assert!(result.handlers.is_empty() && result.warnings.is_empty());
    }
}
