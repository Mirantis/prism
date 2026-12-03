//! Watches `~/.prism/themes/`: a file added, changed or removed there is reported
//! within a second, so an edit made in another editor shows in the running session.
//! The folder may not exist yet; it is picked up once it does.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::event::{AppEvent, AppTx};

const INTERVAL: Duration = Duration::from_secs(1);

/// Each file's name, modification time and size.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            // Through a symlink, so an edit to a linked theme file is seen too.
            let meta = std::fs::metadata(e.path()).ok()?;
            Some((e.path(), meta.modified().ok(), meta.len()))
        })
        .collect();
    files.sort();
    files
}

/// Send `AppEvent::ThemesChanged` whenever the folder's files change.
pub fn watch(dir: PathBuf, tx: AppTx) {
    tokio::spawn(async move {
        let mut last = snapshot(&dir);
        loop {
            tokio::time::sleep(INTERVAL).await;
            let now = snapshot(&dir);
            if now == last {
                continue;
            }
            last = now;
            if tx.send(AppEvent::ThemesChanged).is_err() {
                return;
            }
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn an_edit_to_a_linked_theme_file_changes_the_snapshot() {
        let dotfiles = tempfile::tempdir().unwrap();
        let themes = tempfile::tempdir().unwrap();
        let target = dotfiles.path().join("mine.json");
        std::fs::write(&target, "{}").unwrap();
        std::os::unix::fs::symlink(&target, themes.path().join("mine.json")).unwrap();
        let before = snapshot(themes.path());
        std::fs::write(&target, "{\"name\": \"Mine\"}").unwrap();
        assert_ne!(snapshot(themes.path()), before);
    }
}
