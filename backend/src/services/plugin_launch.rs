//! How a plugin's subprocess is named and placed, for a stdio MCP server and a hook
//! handler alike: the single-token `command`, the `${PLUGIN_ROOT}` and
//! `${PLUGIN_DATA}` placeholders, and the containment of a plugin path (Agent
//! Plugins §4.1, §7 and §9).

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// Substituted into `args`, `env` values and `cwd`, never into `command` (§9.2).
static PLACEHOLDER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{(PLUGIN_ROOT|PLUGIN_DATA)\}").unwrap());

/// A command is one executable token. It runs with no shell, so these characters
/// are never interpreted; refusing them turns `"command": "uvx foo"` into a clear
/// message instead of a missing file named `uvx foo`.
static COMMAND_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^[^\s;|&$<>`"'\\\n]+$"#).unwrap());

/// The two directories a plugin's subprocess is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDirs<'a> {
    /// Absolute path to the plugin root: `PLUGIN_ROOT`.
    pub root: &'a str,
    /// Absolute path to the plugin's persistent data dir: `PLUGIN_DATA`.
    pub data: &'a str,
}

/// One non-recursive pass. A replacement is never rescanned, so a value that
/// expands to the literal characters `${PLUGIN_DATA}` stays literal, as §9.2
/// requires. Any other `${...}` is left alone.
pub fn expand(value: &str, dirs: &PluginDirs) -> String {
    PLACEHOLDER_RE
        .replace_all(value, |caps: &regex::Captures| match &caps[1] {
            "PLUGIN_ROOT" => dirs.root.to_string(),
            _ => dirs.data.to_string(),
        })
        .into_owned()
}

/// `command` as the process is started with it: a bare name as written, found on
/// `PATH`, or a `./` path made absolute inside `plugin_root`. `Err` is why it is
/// refused, to follow the field's name.
pub fn resolve_command(command: &str, plugin_root: &str) -> Result<String, &'static str> {
    if !COMMAND_TOKEN_RE.is_match(command) {
        return Err("must be a single token — put arguments in \"args\"");
    }
    if command.starts_with("./") {
        let abs = path_text(&resolve_path(plugin_root, command));
        if !contains(plugin_root, &abs) {
            return Err("escapes the plugin directory");
        }
        return Ok(abs);
    }
    if command.contains('/') || command.contains('\\') {
        return Err("must be a bare executable name or begin with \"./\"");
    }
    Ok(command.to_string())
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `path.resolve(base, target)`: `target` against `base` (itself against the
/// process cwd), with `.` and `..` removed lexically.
pub fn resolve_path(base: &str, target: &str) -> PathBuf {
    let mut joined = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    joined.push(base);
    joined.push(target);
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Whether `target` stays within `base`. Compared lexically first, then again
/// through `realpath` when both paths exist, so a symlink planted inside the
/// plugin cannot point a subprocess somewhere else. `PLUGIN_DATA` is created
/// just before launch, so a not-yet-existing path is checked lexically only.
pub fn contains(base: &str, target: &str) -> bool {
    if !within(&resolve_path(base, ""), &resolve_path(target, "")) {
        return false;
    }
    match (std::fs::canonicalize(base), std::fs::canonicalize(target)) {
        (Ok(real_base), Ok(real_target)) => within(&real_base, &real_target),
        // One of them doesn't exist yet — the lexical check stands.
        _ => true,
    }
}

fn within(base: &Path, target: &Path) -> bool {
    target.starts_with(base)
}

/// The keys of `entry` that aren't in `allowed`, sorted.
///
/// Named in the diagnostic rather than counted, so an author knows what to delete.
pub fn unknown_fields(entry: &Map<String, Value>, allowed: &[&str]) -> Vec<String> {
    let mut unknown: Vec<String> = entry
        .keys()
        .filter(|k| !allowed.contains(&k.as_str()))
        .cloned()
        .collect();
    unknown.sort();
    unknown
}

pub fn is_string_array(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
}

/// Whether `v` is an `extensions` field: an object of objects keyed by namespace
/// (§8.1). The contents of a namespace are never read.
pub fn is_extensions_object(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|namespaces| namespaces.values().all(Value::is_object))
}
