//! Where a file tool (`shell_read_file`, `shell_write_file`, `shell_edit_file`,
//! `share_file`) may work: the workspace and the skills and plugins directories, and
//! never the rest of the runtime's data dir.

use super::workspace::is_inside_workspace;
use crate::lib::data_dir::resolve_data_dir;
use crate::lib::execution_environments::get_execution_environment::get_execution_environment;

/// Where a file tool may work, beyond the workspace root.
///
/// A skill and a plugin are installed by landing a bundle in the data dir, which is what
/// the `# Skills` and `# Plugins` sections of the prompt tell the agent to do. `shell_exec`
/// has always been able to write there — it takes a command rather than a path, so nothing
/// checks where it lands — so a file tool refusing the same write left the two disagreeing
/// and made the prompt's own instruction false for one of them.
///
/// Read on each call rather than once: `PRISM_SKILLS_DIR` and `PRISM_PLUGINS_DIR` move
/// these, and a test sets them per case.
fn install_dirs() -> Vec<String> {
    let paths = get_execution_environment().paths();
    vec![paths.skills_dir, paths.plugins_dir]
}

/// Why a file tool refuses `full_path`, or `None` when it may use it.
///
/// The rest of the data dir is refused even inside the workspace, as in the image, where
/// the data dir is `$HOME/.prism` and the workspace is `$HOME`. The database, the stored
/// attachments and the saved tool outputs are the runtime's own files, and a tool that
/// overwrites a whole file has no business in them. A permitted directory inside the data
/// dir (the skills dir, or a workspace placed there) stays permitted.
pub(crate) fn reject_path(full_path: &str, workspace: &str) -> Option<String> {
    let install = install_dirs();
    let holding: Vec<&str> = std::iter::once(workspace)
        .chain(install.iter().map(String::as_str))
        .filter(|dir| is_inside_workspace(full_path, dir))
        .collect();
    let places = format!("{workspace}, or into {}", install.join(" or "));
    if holding.is_empty() {
        return Some(format!("Path outside workspace. Write under {places}."));
    }
    let data_dir = resolve_data_dir();
    let in_data_dir = is_inside_workspace(full_path, &data_dir);
    let permitted_within = holding
        .iter()
        .any(|dir| is_inside_workspace(dir, &data_dir));
    if in_data_dir && !permitted_within {
        return Some(format!(
            "Path is in the runtime's data directory {data_dir}. Write under {places}."
        ));
    }
    None
}
