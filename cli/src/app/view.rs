//! The frame: what the session draws, built fresh from its state.

use std::path::Path;
use std::time::Duration;

use super::{App, Panel};
use crate::attachments::format_file_size;
use crate::protocol::TurnState;
use crate::term::style::{Color, Style};
use crate::term::text::{Line, Span, wrap_lines};
use crate::term::theme::{self, spectrum_at};
use crate::ui::command_popup::{PopupItem, command_popup};
use crate::ui::generated_ui;
use crate::ui::header::{HeaderProps, header};
use crate::ui::layout::{El, col, drawn_text_width, frame, row, styled};
use crate::ui::llm_warning::llm_provider_warning;
use crate::ui::logo::logo_lines;
use crate::ui::message_list::{MessageListProps, SHOWN_ENTRIES, Screen, message_list};
use crate::ui::spinner::{Live, spinner_row};
use crate::ui::status_bar::{StatusBarProps, prettify_model_id, status_bar};

/// The name the composer's drawn width is recorded under.
const COMPOSER: &str = "composer";

/// `~/dev/project` for a folder under `home`, compared by whole path components.
pub(super) fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// A full-width rule: faint, or the logo's spectrum moving along it while the agent works.
fn rule(columns: usize, working: Option<usize>) -> Line {
    let width = columns.saturating_sub(1);
    let Some(frame) = working else {
        return Line::styled("─".repeat(width), theme::faint());
    };
    let mut line = Line::new();
    for i in 0..width {
        // The spectrum spans the rule twice and drifts one cell a frame.
        let t = ((i + frame) % (2 * width.max(1))) as f64 / width.max(1) as f64;
        let t = if t > 1.0 { 2.0 - t } else { t };
        let (r, g, b) = spectrum_at(t);
        line.push(Span::new("━", Style::new().fg(Color::Rgb(r, g, b))));
    }
    line
}

impl App {
    pub(super) fn frame(&mut self) -> Vec<Line> {
        let el = self.view();
        let lines = frame(&el, self.columns);
        // Without a composer on screen there is no row to move between.
        self.composer_width = drawn_text_width(COMPOSER).unwrap_or(0);
        lines
    }

    fn view(&mut self) -> El {
        if self.shutting_down {
            return col(vec![styled("Shutting down…", theme::warn())])
                .pad_x(1)
                .pad_y(1)
                .el();
        }
        if let Some(list) = &self.resume {
            return list.view(self.columns);
        }
        // A child process owns the terminal: draw nothing.
        if self.suspended {
            return col(vec![]).el();
        }
        let show_sign_in = self.show_sign_in();
        let mut children = vec![El::Raw(self.welcome())];
        if let Some(warning) = self.llm_provider.as_ref().and_then(llm_provider_warning) {
            children.push(col(vec![warning]).pad_x(1).el());
        }
        if show_sign_in && let (Some(panel), Some(request)) = (&self.sign_in_panel, &self.sign_in) {
            children.push(col(vec![panel.view(request)]).pad_x(1).el());
        }
        if let Some(panel) = &self.panel {
            if !show_sign_in {
                let view = match panel {
                    Panel::Schedules(p) => p.view(true, self.spinner_frame),
                    Panel::Config(p) => p.view(self.columns, self.rows, self.spinner_frame),
                    Panel::Webhooks(p) => p.view(true, self.spinner_frame),
                };
                children.push(col(vec![view]).pad_x(1).el());
            }
        } else if !show_sign_in {
            children.extend(self.chat_view());
        }
        if !self.cfg.hide_status_bar {
            let hints = self.hints();
            children.push(El::Raw(vec![status_bar(
                self.status_props(),
                &hints,
                self.columns,
            )]));
        }
        col(children).el()
    }

    /// The welcome card. It is the top of every frame, so it shows values that change
    /// only when the person changes them (the agent's model or name), not the model
    /// each turn ran: a change there after it scrolled away repaints the whole screen.
    fn welcome(&mut self) -> Vec<Line> {
        let model = self
            .life
            .model
            .as_deref()
            .or(self.cfg.model_id.as_deref())
            .map(prettify_model_id);
        let logo = logo_lines(&self.graphics, &mut self.logo);
        header(
            HeaderProps {
                agent_name: self.agent_name(),
                version: &self.version,
                model: model.as_deref(),
                folder: &self.folder,
            },
            logo,
            self.columns,
        )
    }

    fn status_props(&self) -> StatusBarProps<'_> {
        StatusBarProps {
            model: self.model_name(),
            error: self.status_error.as_ref().map(|d| d.as_deref()),
            context_used_percent: self.context_usage.as_ref().map(|u| u.used_percent),
            update_available_version: self.update_available.as_deref(),
            schedules: self.life.schedules,
            goal: self.life.goal.as_ref().map(|g| {
                if g.max_turns > 0.0 {
                    format!("goal {}/{}", g.turn_count, g.max_turns)
                } else {
                    "goal".into()
                }
            }),
        }
    }

    /// The newest generated UI on screen with buttons that can still be pressed, and its
    /// buttons. A UI pressed here waits for its pressed state, so it is pressed once.
    pub(super) fn pressable_ui(&self) -> Option<(String, generated_ui::GeneratedUi)> {
        self.entries.iter().rev().take(SHOWN_ENTRIES).find_map(|e| {
            let ui = generated_ui::block_of(&e.message)?;
            (!ui.buttons().is_empty() && !self.pressed_uis.contains(&ui.id))
                .then(|| (e.message.id.clone(), ui))
        })
    }

    /// The keys that matter now, most important first.
    fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if let Some(q) = &self.question {
            return q.hints();
        }
        if self.ui_focus.is_some() {
            return vec![
                ("←→", "choose"),
                ("enter", "press"),
                ("esc", "back to composer"),
            ];
        }
        if (self.slash_mode() || self.attach_mode()) && self.popup_len() > 0 {
            return vec![("↑↓", "select"), ("tab", "complete"), ("enter", "choose")];
        }
        let mut hints = Vec::new();
        match self.turn_state() {
            TurnState::Running => hints.push(("esc", "stop")),
            TurnState::Queued => hints.push(("esc", "cancel")),
            TurnState::Idle => {}
        }
        if self.waiting_card().is_some() {
            hints.push(("tab", "answer"));
        } else if self.pressable_ui().is_some() {
            hints.push(("tab", "buttons"));
        }
        if let Some(m) = self.latest_with_calls() {
            let expanded = self.expanded_message_id.as_deref() == Some(m.id.as_str());
            hints.push(("ctrl+o", if expanded { "collapse" } else { "tool details" }));
        }
        hints
    }

    fn live(&self) -> Live<'_> {
        let elapsed = self.turn_started.map_or(Duration::ZERO, |t| t.elapsed());
        match self.turn_state() {
            TurnState::Running => {
                let step = self.last_turn.as_ref().and_then(|t| t.step.as_ref());
                Live::Working {
                    tool: step.map(|s| s.tool.as_str()),
                    step: step.map(|s| s.index),
                    elapsed,
                }
            }
            TurnState::Queued => Live::Queued { elapsed },
            TurnState::Idle if self.compacting => Live::Compacting {
                elapsed: self.compact_started.map_or(Duration::ZERO, |t| t.elapsed()),
            },
            TurnState::Idle => Live::Idle,
        }
    }

    fn chat_view(&self) -> Vec<El> {
        let screen = Screen {
            columns: self.columns,
            rows: self.rows,
            graphics: self.graphics,
            images: &self.images,
            markdown: &self.markdown,
            rows_cache: &self.rows_cache,
        };
        let focus = self.ui_focus.as_ref().map(|(id, at)| (id.as_str(), *at));
        let mut out = vec![message_list(
            MessageListProps {
                agent_name: self.agent_name(),
                me: self.me.as_ref(),
                entries: &self.entries,
                expanded_message_id: self.expanded_message_id.as_deref(),
                focus,
            },
            &screen,
            self.columns.saturating_sub(1),
        )];
        if !self.staged.is_empty() {
            let mut line = Line::from_spans(vec![Span::plain(" ")]);
            for a in &self.staged {
                line.push(Span::new(
                    format!(" 📎 {} ({}) ", a.filename, format_file_size(a.size_bytes)),
                    theme::info(),
                ));
            }
            line.push(Span::new("  /detach to remove", theme::dim()));
            out.push(El::Raw(wrap_lines(&[line], self.columns.saturating_sub(1))));
        }
        let live = self.live();
        let working = !matches!(live, Live::Idle);
        out.push(El::Raw(vec![spinner_row(
            live,
            self.spinner_frame,
            self.columns,
        )]));
        if let Some(q) = &self.question {
            let mut lines = q.view(self.agent_name(), self.columns.saturating_sub(1));
            lines.push(rule(self.columns, None));
            out.push(El::Raw(lines));
            return out;
        }
        out.push(El::Raw(vec![rule(
            self.columns,
            working.then_some(self.spinner_frame),
        )]));
        let prompt = styled(" › ", theme::accent().bold());
        let field = if self.composer.value.is_empty() && self.ui_focus.is_none() {
            row(vec![
                self.composer
                    .view(true, !self.cfg.hide_cursor)
                    .record(COMPOSER)
                    .el(),
                styled(format!("Message {}", self.agent_name()), theme::faint()),
            ])
            .el()
        } else {
            self.composer
                .view(self.ui_focus.is_none(), !self.cfg.hide_cursor)
                .record(COMPOSER)
                .el()
        };
        out.push(row(vec![prompt, field]).el());
        out.push(El::Raw(vec![rule(self.columns, None)]));
        if self.slash_mode() || self.attach_mode() {
            let items: Vec<PopupItem> = if self.slash_mode() {
                self.filtered_commands()
                    .iter()
                    .map(|c| PopupItem {
                        name: c.name.into(),
                        description: c.description.into(),
                        args: c.args.into(),
                        group: Some(c.group.title()),
                    })
                    .collect()
            } else {
                self.path_suggestions()
                    .iter()
                    .map(|s| PopupItem {
                        description: if s.is_directory {
                            "folder".into()
                        } else {
                            String::new()
                        },
                        name: s.display.clone(),
                        args: String::new(),
                        group: None,
                    })
                    .collect()
            };
            let typed = if self.slash_mode() {
                self.composer.value.as_str()
            } else {
                ""
            };
            let lines = command_popup(
                &items,
                self.safe_index(),
                typed,
                self.columns.saturating_sub(1),
            );
            if !lines.is_empty() {
                out.push(El::Raw(lines));
                out.push(El::Raw(vec![Line::new()]));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_folder_reads_as_a_tilde_by_whole_components() {
        let home = Some(Path::new("/home/al"));
        assert_eq!(tilde(Path::new("/home/al/dev/x"), home), "~/dev/x");
        assert_eq!(tilde(Path::new("/home/al"), home), "~");
        assert_eq!(tilde(Path::new("/home/alice/x"), home), "/home/alice/x");
        assert_eq!(tilde(Path::new("/srv/x"), None), "/srv/x");
    }

    #[test]
    fn the_working_rule_runs_the_spectrum() {
        let still = rule(10, None);
        assert_eq!(still.text(), "─────────");
        let moving = rule(10, Some(3));
        assert_eq!(moving.text(), "━━━━━━━━━");
        assert_ne!(rule(10, Some(3)), rule(10, Some(4)));
    }
}
