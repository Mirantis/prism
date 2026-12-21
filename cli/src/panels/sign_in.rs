//! The username and password for a sign-in the agent asked for.
//!
//! What is typed here goes to the runtime, which enters it in the agent's browser
//! and submits the form. Nothing is written to the conversation.

use super::{PanelAction, PanelMsg, framed, spawn_request};
use crate::event::Ctx;
use crate::protocol::SignInRequest;
use crate::term::input::KeyEvent;
use crate::term::style::{Color, Style};
use crate::ui::layout::{El, col, row, styled};
use crate::ui::text_input::TextInput;

pub enum Msg {
    Done(Result<(), String>),
}

pub struct SignInPanel {
    username: TextInput,
    password: TextInput,
    focused: usize,
    submitting: bool,
    error: Option<String>,
}

impl SignInPanel {
    pub fn new(request: &SignInRequest) -> SignInPanel {
        SignInPanel {
            username: TextInput::default(),
            password: TextInput::masked('•'),
            focused: if request.password_only { 1 } else { 0 },
            submitting: false,
            error: None,
        }
    }

    fn submit(&mut self, request: &SignInRequest, ctx: &Ctx) {
        if self.password.value.is_empty() {
            self.error = Some("A password is required.".into());
            return;
        }
        self.submitting = true;
        self.error = None;
        let (id, username, password) = (
            request.id.clone(),
            self.username.value.clone(),
            self.password.value.clone(),
        );
        let api = ctx.api.clone();
        spawn_request(
            ctx,
            async move {
                api.sign_in_for_computer(&id, &username, &password)
                    .await
                    .map_err(|e| e.message)
            },
            |result| PanelMsg::SignIn(Msg::Done(result)),
        );
    }

    pub fn on_msg(&mut self, msg: Msg) -> PanelAction {
        let Msg::Done(result) = msg;
        self.submitting = false;
        match result {
            Ok(()) => {
                self.username.reset("");
                self.password.reset("");
                PanelAction::Close
            }
            Err(e) => {
                self.error = Some(e);
                PanelAction::None
            }
        }
    }

    pub fn handle_key(&mut self, ev: &KeyEvent, request: &SignInRequest, ctx: &Ctx) -> PanelAction {
        let k = &ev.key;
        // Return submits the form with or without Shift or Option, so it types nothing.
        if !self.submitting && !k.ret {
            let field = if self.focused == 0 {
                &mut self.username
            } else {
                &mut self.password
            };
            field.handle(ev, true, None);
        }
        if self.submitting {
            return PanelAction::None;
        }
        if k.escape {
            return PanelAction::Close;
        }
        if k.ret {
            self.submit(request, ctx);
            return PanelAction::None;
        }
        if request.password_only {
            return PanelAction::None;
        }
        if k.tab || k.up || k.down {
            self.focused = 1 - self.focused;
            let field = if self.focused == 0 {
                &mut self.username
            } else {
                &mut self.password
            };
            let value = field.value.clone();
            field.reset(&value);
        }
        PanelAction::None
    }

    pub fn view(&self, request: &SignInRequest) -> El {
        let label = |text: &str, focused: bool| {
            let style = if focused {
                Style::new().fg(Color::Cyan).bold()
            } else {
                Style::default()
            };
            row(vec![styled(text.to_string(), style)]).width(12).el()
        };
        let mut children = vec![
            styled("Prism needs a sign-in", Style::new().bold().fg(Color::Cyan)),
            styled(request.reason.clone(), Style::default()),
        ];
        if !request.password_only {
            children.push(
                row(vec![
                    label("Username", self.focused == 0),
                    self.username
                        .view(self.focused == 0 && !self.submitting, true)
                        .el(),
                ])
                .margin_top(1)
                .el(),
            );
        }
        children.push(
            row(vec![
                label("Password", self.focused == 1),
                self.password
                    .view(self.focused == 1 && !self.submitting, true)
                    .el(),
            ])
            .el(),
        );
        let note = match &request.site {
            Some(site) => {
                format!("Prism types these into {site} and signs in. It never sees the password.")
            }
            None => {
                "Prism types these into the page it is on and signs in. It never sees the password."
                    .into()
            }
        };
        children.push(
            col(vec![styled(note, Style::new().dim())])
                .margin_top(1)
                .el(),
        );
        let hint = if self.submitting {
            "signing in…"
        } else {
            "tab to move · enter to sign in · esc to close"
        };
        framed(children, self.error.as_deref(), hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::offline_ctx;
    use crate::term::input::key_event;

    /// Enter, Option+Enter, and Shift+Enter in the kitty protocol and in xterm's modifyOtherKeys.
    const ENTERS: [&str; 4] = ["\r", "\x1b\r", "\x1b[13;2u", "\x1b[27;2;13~"];

    #[tokio::test]
    async fn submits_the_fields_as_typed_on_a_modified_enter() {
        let request = SignInRequest {
            id: "s1".into(),
            reason: "Sign in to the example site".into(),
            site: None,
            password_only: false,
            thread_id: None,
        };
        for enter in ENTERS {
            let ctx = offline_ctx();
            let mut panel = SignInPanel::new(&request);
            // The cursor ends inside the password, before its last character.
            for key in ["ana", "\t", "secret", "\x1b[D", enter] {
                panel.handle_key(&key_event(key).unwrap(), &request, &ctx);
            }
            assert!(panel.submitting, "{enter:?}");
            assert_eq!(panel.username.value, "ana", "{enter:?}");
            assert_eq!(panel.password.value, "secret", "{enter:?}");
        }
    }
}
