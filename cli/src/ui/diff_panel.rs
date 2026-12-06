//! The `/diff` panel: the uncommitted changes in the conversation's folder, beside
//! the chat. It reads the changes again after every turn, and PageUp and PageDown
//! scroll it.

use crate::api::WorkspaceDiff;
use crate::term::style::Style;
use crate::term::text::{Line, Span};
use crate::term::theme::{self, theme};
use crate::ui::tool_call::fit;

/// The narrowest terminal that shows the panel beside the chat. A narrower one
/// shows it above the composer.
pub const SIDE_BY_SIDE_COLUMNS: usize = 100;

pub struct DiffPanel {
    /// The last answer: the changes, or why there are none to show. `None` until the
    /// first answer.
    diff: Option<Result<WorkspaceDiff, String>>,
    /// The answer's lines as last drawn, so a frame formats no more than it shows.
    drawn: Option<Drawn>,
    scroll: usize,
}

struct Drawn {
    width: usize,
    revision: u64,
    lines: Vec<Line>,
}

impl DiffPanel {
    pub fn new() -> DiffPanel {
        DiffPanel {
            diff: None,
            drawn: None,
            scroll: 0,
        }
    }

    pub fn loaded(&mut self, diff: Result<WorkspaceDiff, String>) {
        self.diff = Some(diff);
        self.drawn = None;
    }

    /// Move the view `rows` lines down, or up for a negative count.
    pub fn scroll_by(&mut self, rows: isize) {
        self.scroll = self.scroll.saturating_add_signed(rows);
    }

    /// The panel as `height` lines of at most `width` columns.
    pub fn view(&mut self, width: usize, height: usize) -> Vec<Line> {
        let wanted = self.scroll;
        let body = self.body(width);
        let mut out = vec![
            Line::from_spans(vec![
                Span::new("Uncommitted changes", Style::new().bold()),
                Span::new("  pgup/pgdn", theme::faint()),
            ]),
            Line::new(),
        ];
        let room = height.saturating_sub(out.len());
        // The last screen of the body is as far as it scrolls.
        let scroll = wanted.min(body.len().saturating_sub(room));
        out.extend(body.iter().skip(scroll).take(room).cloned());
        self.scroll = scroll;
        out.resize_with(height, Line::new);
        out.truncate(height);
        for line in &mut out {
            line.truncate_to(width);
        }
        out
    }

    /// The lines under the header, formatted again only for a new answer, width or theme.
    fn body(&mut self, width: usize) -> &[Line] {
        let revision = theme::revision();
        let stale = !self
            .drawn
            .as_ref()
            .is_some_and(|drawn| drawn.width == width && drawn.revision == revision);
        if stale {
            let lines = match &self.diff {
                None => vec![Line::styled("Reading the changes…", theme::dim())],
                Some(Err(error)) => vec![Line::styled(error.clone(), theme::err())],
                Some(Ok(diff)) => body(diff, width),
            };
            self.drawn = Some(Drawn {
                width,
                revision,
                lines,
            });
        }
        self.drawn.as_ref().map_or(&[], |drawn| &drawn.lines)
    }
}

/// The changed files with their counts, then the patch.
fn body(diff: &WorkspaceDiff, width: usize) -> Vec<Line> {
    if diff.files.is_empty() {
        return vec![Line::styled(
            format!("No changes in {}.", diff.workspace_root),
            theme::dim(),
        )];
    }
    let (added, removed) = diff
        .files
        .iter()
        .fold((0, 0), |(a, r), f| (a + f.additions, r + f.deletions));
    let plural = if diff.files.len() == 1 { "" } else { "s" };
    let mut out = vec![Line::from_spans(vec![
        Span::plain(format!("{} file{plural} ", diff.files.len())),
        Span::new(format!("+{added}"), theme::ok()),
        Span::plain(" "),
        Span::new(format!("−{removed}"), theme::err()),
    ])];
    for file in &diff.files {
        let new = if file.untracked { " (new)" } else { "" };
        let counts = format!("+{} −{}", file.additions, file.deletions);
        let name = fit(
            &format!("{}{new}", file.path),
            width.saturating_sub(counts.len() + 3),
        );
        out.push(Line::from_spans(vec![
            Span::new(format!("  {name} "), theme::info()),
            Span::new(format!("+{}", file.additions), theme::ok()),
            Span::plain(" "),
            Span::new(format!("−{}", file.deletions), theme::err()),
        ]));
    }
    if diff.truncated {
        out.push(Line::styled(
            "Some changes are too large to show here.",
            theme::warn(),
        ));
    }
    out.push(Line::new());
    let t = theme();
    for line in diff.patch.lines() {
        let style = if line.starts_with("diff --git") {
            Style::new().bold()
        } else if line.starts_with("+++") || line.starts_with("---") {
            theme::dim()
        } else if line.starts_with('+') {
            Style {
                bg: t.added,
                ..theme::ok()
            }
        } else if line.starts_with('-') {
            Style {
                bg: t.removed,
                ..theme::err()
            }
        } else if line.starts_with("@@") {
            theme::info()
        } else {
            Style::default()
        };
        out.push(Line::styled(fit(line, width), style));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::thread_reports::ChangedFile;

    fn diff() -> WorkspaceDiff {
        WorkspaceDiff {
            workspace_root: "/repo".into(),
            files: vec![ChangedFile {
                path: "src/a.rs".into(),
                additions: 1,
                deletions: 1,
                untracked: false,
            }],
            patch: "diff --git a/src/a.rs b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\n".into(),
            truncated: false,
        }
    }

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect()
    }

    #[test]
    fn draws_new_changes_once_they_arrive() {
        let mut panel = DiffPanel::new();
        panel.loaded(Ok(diff()));
        assert_eq!(text(&panel.view(40, 12))[8], "+new");
        let mut changed = diff();
        changed.patch = changed.patch.replace("+new", "+newer");
        panel.loaded(Ok(changed));
        assert_eq!(text(&panel.view(40, 12))[8], "+newer");
    }

    #[test]
    fn lists_the_files_then_the_patch() {
        let mut panel = DiffPanel::new();
        panel.loaded(Ok(diff()));
        let lines = text(&panel.view(40, 12));
        assert_eq!(lines.len(), 12);
        assert_eq!(lines[2], "1 file +1 −1");
        assert_eq!(lines[3], "  src/a.rs +1 −1");
        assert_eq!(lines[7], "-old");
        assert_eq!(lines[8], "+new");
    }

    #[test]
    fn keeps_every_line_inside_the_panel() {
        let mut panel = DiffPanel::new();
        panel.loaded(Err("/a/long/folder/name is not in a git repository.".into()));
        let lines = panel.view(20, 3);
        assert!(lines.iter().all(|line| line.width() <= 20));
        assert_eq!(lines[0].text(), "Uncommitted changes ");
    }

    #[test]
    fn scrolls_no_further_than_the_last_screen() {
        let mut panel = DiffPanel::new();
        panel.loaded(Ok(diff()));
        panel.scroll_by(100);
        let lines = text(&panel.view(40, 5));
        assert_eq!(lines[2..], ["@@ -1 +1 @@", "-old", "+new"]);
        panel.scroll_by(-100);
        assert_eq!(text(&panel.view(40, 5))[2], "1 file +1 −1");
    }

    #[test]
    fn says_why_there_is_no_diff() {
        let mut panel = DiffPanel::new();
        panel.loaded(Err("/tmp is not in a git repository.".into()));
        assert_eq!(
            text(&panel.view(40, 3))[2],
            "/tmp is not in a git repository."
        );
    }
}
