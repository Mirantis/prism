//! What each key does: Ctrl+C everywhere, the screen that has the keyboard, and
//! the composer with its popup and history. A colour reply from the terminal goes to
//! the theme before any key is read.

use super::{App, PASTE_KEY, Panel, last_message_content, next_target};
use crate::attachments::{dropped_image_path, latest_turn_attachments};
use crate::commands::{
    self, CommandContext, SlashTarget, find_exact, parse_command_line, resolve_slash, run_extension,
};
use crate::event::AppEvent;
use crate::panels::PanelAction;
use crate::panels::resume::Pick;
use crate::protocol::{MAX_MESSAGE_CHARS, TurnState};
use crate::shell_command::{format_shell_record, run_shell_command, shell_command_of};
use crate::term::input::{KeyEvent, key_event};
use crate::term::text::js_len;
use crate::theming::terminal_colors::parse_reply;
use crate::ui::cursor_motion::Vertical;
use crate::ui::message_list::TURN_END;
use crate::ui::question_card::PanelKey;
use crate::ui::text_input::Edit;

impl App {
    pub(super) fn on_input_event(&mut self, event: &str) {
        if let Some(reply) = parse_reply(event) {
            if !self.suspended {
                self.on_terminal_reply(reply);
            }
            return;
        }
        let Some(ev) = key_event(event) else { return };
        if self.suspended || self.shutting_down {
            return;
        }
        // Ctrl+C works everywhere, a panel included.
        if ev.is_ctrl('c') {
            self.shutting_down = true;
            return;
        }
        if let Some(list) = &mut self.resume {
            if self.resuming {
                return;
            }
            match list.handle_key(&ev) {
                Pick::Select(thread_id) => self.select_resumed(thread_id),
                Pick::Cancel => self.shutting_down = true,
                Pick::None => {}
            }
            return;
        }
        if self.show_sign_in() {
            let ctx = self.ctx.clone();
            if let (Some(panel), Some(request)) = (&mut self.sign_in_panel, &self.sign_in)
                && panel.handle_key(&ev, request, &ctx) == PanelAction::Close
            {
                self.close_sign_in();
            }
            return;
        }
        if let Some(panel) = &mut self.panel {
            let ctx = self.ctx.clone();
            let action = match panel {
                Panel::Schedules(p) => p.handle_key(&ev, &ctx),
                Panel::Config(p) => p.handle_key(&ev, &ctx, self.columns, self.rows),
                Panel::Webhooks(p) => p.handle_key(&ev, &ctx),
                Panel::Extensions(p) => p.handle_key(&ev, &ctx),
                Panel::Feedback(p) => p.handle_key(&ev, &ctx),
            };
            if action == PanelAction::Close {
                self.close_panel();
            }
            return;
        }
        if self.theme_editor.is_some() {
            self.on_theme_editor_key(&ev);
            return;
        }
        if self.theme_picker.is_some() {
            self.on_theme_picker_key(&ev);
            return;
        }
        if self.question.is_some() {
            self.on_question_key(&ev);
            return;
        }
        if self.ui_focus.is_some() {
            self.on_buttons_key(&ev);
            return;
        }
        // A draft that starts a command, typed or pasted, reads the extension commands again.
        let was_command = self.composer.value.starts_with('/');
        self.on_chat_key(&ev);
        if !was_command && self.composer.value.starts_with('/') {
            self.refresh_extension_commands();
        }
    }

    /// A whole paste. An empty one reads as Ctrl+V. A dropped image file, whose path the
    /// terminal pastes, is staged when the draft is empty. Any other paste is text.
    pub(super) fn on_paste(&mut self, events: Vec<String>) {
        if events.is_empty() {
            self.on_input_event(PASTE_KEY);
            return;
        }
        if self.composer_has_keyboard()
            && self.composer.value.is_empty()
            && let Some(path) = dropped_image_path(&events.concat())
        {
            self.stage_file(path);
            return;
        }
        for event in events {
            self.on_input_event(&event);
        }
    }

    /// No other screen, card or button takes the keys, as `on_input_event` gives them out.
    fn composer_has_keyboard(&self) -> bool {
        !self.suspended
            && !self.shutting_down
            && self.resume.is_none()
            && !self.show_sign_in()
            && self.panel.is_none()
            && self.theme_editor.is_none()
            && self.theme_picker.is_none()
            && self.question.is_none()
            && self.ui_focus.is_none()
    }

    /// Keys while a question card has the keyboard: choose, answer, or leave it to the chat.
    fn on_question_key(&mut self, ev: &KeyEvent) {
        let Some(panel) = self.question.as_mut() else {
            return;
        };
        match panel.handle_key(ev) {
            PanelKey::None => {}
            PanelKey::Dismiss => self.question = None,
            PanelKey::Submit(answers) => {
                panel.sending = true;
                let card_id = panel.card.id.clone();
                let ctx = self.ctx.clone();
                tokio::spawn(async move {
                    let error = ctx
                        .api
                        .answer_question_card(&card_id, answers)
                        .await
                        .err()
                        .map(|e| e.detail_or_message());
                    ctx.send(AppEvent::CardAnswered { card_id, error });
                });
            }
        }
    }

    /// Keys while the buttons of a generated UI have the keyboard.
    fn on_buttons_key(&mut self, ev: &KeyEvent) {
        let Some((message_id, at)) = self.ui_focus.clone() else {
            return;
        };
        let Some((_, ui)) = self.pressable_ui().filter(|(id, _)| *id == message_id) else {
            self.ui_focus = None;
            return;
        };
        let buttons = ui.buttons();
        let k = &ev.key;
        if k.escape || (k.tab && k.shift) {
            self.ui_focus = None;
        } else if k.left || k.up {
            self.ui_focus = Some((message_id, (at + buttons.len() - 1) % buttons.len()));
        } else if k.right || k.down || k.tab {
            self.ui_focus = Some((message_id, (at + 1) % buttons.len()));
        } else if k.ret
            || ev
                .input
                .parse::<usize>()
                .is_ok_and(|n| (1..=buttons.len()).contains(&n))
        {
            let index = ev.input.parse::<usize>().map_or(at, |n| n - 1);
            let Some(button) = buttons.get(index) else {
                return;
            };
            self.ui_focus = None;
            self.pressed_uis.insert(ui.id.clone());
            let ctx = self.ctx.clone();
            let (ui_id, element_id) = (ui.id.clone(), button.element_id.clone());
            tokio::spawn(async move {
                if let Err(e) = ctx.api.press_generated_ui(&ui_id, &element_id).await {
                    let error = e.detail_or_message();
                    ctx.send(AppEvent::PressFailed { ui_id, error });
                }
            });
        }
    }

    fn select_resumed(&mut self, thread_id: String) {
        // The picker's own row shows a percentage before the next turn is measured.
        self.context_usage = self
            .resume
            .as_ref()
            .and_then(|r| r.sessions.iter().find(|s| s.id == thread_id))
            .and_then(|s| s.context_usage.clone());
        self.active_thread_id = Some(thread_id.clone());
        self.resuming = true;
        let outs = self.adapter.resume_thread(&thread_id);
        self.apply_outs(outs);
        self.refresh_diff();
    }

    fn on_chat_key(&mut self, ev: &KeyEvent) {
        // PageUp and PageDown scroll the `/diff` panel by half its height.
        if let Some(diff) = &mut self.diff
            && (ev.key.page_up || ev.key.page_down)
        {
            let half = (self.rows / 4).max(1) as isize;
            diff.scroll_by(if ev.key.page_up { -half } else { half });
            return;
        }
        if ev.is_ctrl('v') {
            self.paste_clipboard_image();
            return;
        }
        let popup_open = (self.slash_mode() || self.attach_mode()) && self.popup_len() > 0;
        // While the user walks history, Up and Down stay with the walk, even on an entry
        // that opens the popup, so Down can still bring the draft back.
        let popup_arrows = popup_open && self.history_index.is_none();
        let drawn = (!popup_arrows).then_some(self.composer_text);
        match self.composer.handle(ev, !self.cfg.hide_cursor, drawn) {
            Edit::Changed => {
                // Typing leaves history browsing.
                self.history_index = None;
                self.select_after_edit();
            }
            Edit::Submit => {
                let value = self.composer.value.clone();
                self.on_submit(&value);
                self.clamp_command_index();
                return;
            }
            Edit::Edge(direction) => {
                self.recall_history(direction);
                return;
            }
            Edit::None => {}
        }
        let k = &ev.key;
        // Escape while the conversation works stops it.
        if k.escape && self.turn_state() != TurnState::Idle {
            if !self.adapter.cancel() {
                self.append_system("Not connected, so the response could not be stopped.");
                return;
            }
            if self.turn_state() == TurnState::Queued {
                self.append_marked("Response stopped while queued", TURN_END);
            }
            return;
        }
        // Tab with no popup open opens a waiting question card, else moves to the
        // buttons of the newest generated UI.
        let popup = (self.slash_mode() || self.attach_mode()) && self.popup_len() > 0;
        if k.tab && !popup {
            if self.open_question() {
                return;
            }
            if let Some((id, _)) = self.pressable_ui() {
                self.ui_focus = Some((id, 0));
                return;
            }
        }
        // Ctrl+O opens the details of each of its targets in turn, then closes them.
        if ev.is_ctrl('o') {
            let targets = self.details_targets();
            if !targets.is_empty() {
                let next = next_target(&targets, self.expanded_message_id.as_deref());
                self.expanded_message_id = next.map(|m| m.id.clone());
            }
            return;
        }
        // While a popup is open, Tab completes, and Up and Down move its selection
        // unless the user walks history (`popup_arrows`).
        if popup_open {
            let popup_len = self.popup_len();
            if popup_arrows && k.up {
                self.command_index = (self.command_index + popup_len - 1) % popup_len;
            } else if popup_arrows && k.down {
                self.command_index = (self.command_index + 1) % popup_len;
            } else if k.tab {
                // A completion is an edit, so it ends a history walk and the popup takes Up and Down.
                self.history_index = None;
                if self.slash_mode() {
                    self.accept_highlighted_command();
                } else if let Some(s) = self.path_suggestions().get(self.safe_index()) {
                    // A directory keeps completing inside it; a file is ready to submit.
                    let value = format!(
                        "{}{}{}",
                        Self::attach_prefix(),
                        s.insert,
                        if s.is_directory { "" } else { " " }
                    );
                    self.composer.reset(&value);
                    self.clamp_command_index();
                }
            }
        }
    }

    /// Upload a file and stage it for the next message, as `/attach` does.
    fn stage_file(&mut self, path: std::path::PathBuf) {
        let ctx = self.ctx.clone();
        let staged = self.staged.len();
        tokio::spawn(async move {
            let line = commands::files::stage(&ctx, &path, staged).await;
            ctx.send(AppEvent::System(line));
        });
    }

    /// Stage the clipboard's image as `image-<n>.png`. A failure is one line, and
    /// the draft stays as it is.
    fn paste_clipboard_image(&mut self) {
        let staged = self.staged.len();
        if let Some(line) = commands::files::limit_reached(staged) {
            self.append_system(&line);
            return;
        }
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let dir = std::env::temp_dir().join(format!("prism-paste-{}", uuid::Uuid::new_v4()));
            let path = dir.join(format!("image-{}.png", staged + 1));
            let read = match private_dir(&dir) {
                Ok(()) => crate::clipboard::read_image(&path).await,
                Err(e) => Err(format!("Could not save the clipboard image: {e}")),
            };
            let line = match read {
                Ok(()) => commands::files::stage(&ctx, &path, staged).await,
                Err(line) => line,
            };
            let _ = std::fs::remove_dir_all(&dir);
            ctx.send(AppEvent::System(line));
        });
    }

    /// Recall history, for Up on the composer's first row and Down on its last. Up
    /// keeps the draft, which Down past the newest entry brings back. Each recall
    /// puts the cursor at the end of the value.
    fn recall_history(&mut self, direction: Vertical) {
        let value = match direction {
            Vertical::Up => {
                // At the oldest entry Up changes nothing, so the cursor stays.
                if self.history.is_empty() || self.history_index == Some(0) {
                    return;
                }
                if self.history_index.is_none() {
                    self.draft = self.composer.value.clone();
                }
                let next = self.history_index.map_or(self.history.len() - 1, |i| i - 1);
                self.history_index = Some(next);
                self.history[next].clone()
            }
            Vertical::Down => {
                let Some(i) = self.history_index else { return };
                if i + 1 >= self.history.len() {
                    self.history_index = None;
                    self.draft.clone()
                } else {
                    self.history_index = Some(i + 1);
                    self.history[i + 1].clone()
                }
            }
        };
        self.composer.reset(&value);
        self.clamp_command_index();
    }

    /// The highlighted slash command into the composer as "<name> ". The trailing
    /// space ends slash mode, so the popup closes and arguments can follow.
    fn accept_highlighted_command(&mut self) {
        let commands = self.filtered_commands();
        let Some(chosen) = commands.get(self.safe_index()) else {
            return;
        };
        let value = format!("{} ", chosen.name);
        self.composer.reset(&value);
    }

    fn on_submit(&mut self, text: &str) {
        // With the slash popup open, Enter accepts the highlighted row and sends nothing,
        // unless the draft already names that row and the command runs without an argument.
        if self.slash_mode()
            && let Some(chosen) = self.filtered_commands().get(self.safe_index())
            && chosen.completes_on_enter(text)
        {
            self.accept_highlighted_command();
            return;
        }
        let trimmed = text.trim().to_string();
        // A message of files alone is still a send.
        if trimmed.is_empty() && self.staged.is_empty() {
            return;
        }
        if !trimmed.is_empty() && self.history.last() != Some(&trimmed) {
            self.history.push(trimmed.clone());
        }
        self.history_index = None;

        // `! <command>` runs in this terminal; the command and its output go to the agent.
        if let Some(command) = shell_command_of(&trimmed) {
            self.composer.set_value("");
            if command.is_empty() {
                self.append_system("Type a shell command after !, for example: ! aws sso login");
                return;
            }
            let ctx = self.ctx.clone();
            tokio::spawn(async move {
                match ctx.suspended(move || run_shell_command(&command)).await {
                    Ok(run) => ctx.send(AppEvent::SendMessage(format_shell_record(&run))),
                    Err(e) => ctx.send(AppEvent::System(format!("Could not run the command: {e}"))),
                }
            });
            return;
        }

        // A registered command runs here instead of going to the agent. Staged files wait for a chat send.
        if trimmed.starts_with('/') {
            let (head, args, raw_args) = parse_command_line(&trimmed);
            if let Some(cmd) = find_exact(&head) {
                self.composer.set_value("");
                self.run_command(cmd.id, args, raw_args);
                return;
            }
            self.submit_slash(trimmed, false);
            return;
        }
        self.send_draft(trimmed);
    }

    /// Run a submitted `/name …` draft that names no built-in as an extension command,
    /// or send it to the chat once a read of the extension commands has not matched it.
    pub(super) fn submit_slash(&mut self, draft: String, discovered: bool) {
        let (head, _, raw_args) = parse_command_line(&draft);
        let name = match resolve_slash(&head, &self.extension_commands, discovered) {
            SlashTarget::Extension(command) => command.name.clone(),
            SlashTarget::Chat => return self.send_draft(draft),
            SlashTarget::Discover => {
                // A second Enter while the read runs submits nothing more.
                if self.discovering {
                    return;
                }
                self.discovering = true;
                let ctx = self.ctx.clone();
                tokio::spawn(async move {
                    let commands = ctx
                        .api
                        .list_extension_commands()
                        .await
                        .map_err(|e| e.detail_or_message());
                    ctx.send(AppEvent::SlashDiscovered { draft, commands });
                });
                return;
            }
        };
        self.clear_composer_of(&draft);
        let ctx = self.ctx.clone();
        let thread_id = self.active_thread_id.clone();
        tokio::spawn(async move {
            let text = run_extension(&ctx.api, &name, &raw_args, thread_id.as_deref()).await;
            ctx.send(AppEvent::CommandDone(text));
        });
    }

    /// Empty the composer, unless it was edited after `draft` was submitted.
    fn clear_composer_of(&mut self, draft: &str) {
        if self.composer.value.trim() == draft {
            self.composer.set_value("");
        }
    }

    /// Send a trimmed draft to the agent, with the staged files.
    fn send_draft(&mut self, trimmed: String) {
        // The draft stays in the composer, so nothing typed is lost.
        let chars = js_len(&trimmed);
        if chars > MAX_MESSAGE_CHARS {
            self.append_system(&format!(
                "That message has {chars} characters. The limit is {MAX_MESSAGE_CHARS}."
            ));
            return;
        }
        self.clear_composer_of(&trimmed);
        let to_send = std::mem::take(&mut self.staged);
        self.send_message(trimmed, to_send);
    }

    fn run_command(&mut self, id: commands::CommandId, args: Vec<String>, raw_args: String) {
        let messages: Vec<_> = self.entries.iter().map(|e| &e.message).collect();
        let c = CommandContext {
            ctx: self.ctx.clone(),
            last_message_content: last_message_content(&self.entries),
            args,
            raw_args,
            thread_id: self.active_thread_id.clone(),
            recent_attachments: latest_turn_attachments(&messages),
            staged_attachments: self.staged.clone(),
            hidden: self.hidden_commands(),
        };
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let result = commands::run(id, c).await;
            ctx.send(AppEvent::CommandDone(result));
        });
    }
}

/// A directory only this user can open, for a clipboard image on its way to the runtime.
fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}
