//! `/feedback`: a message to the Prism team, sent as written once the person
//! presses Enter.

use super::{PanelAction, PanelMsg, framed, spawn_request};
use crate::event::{AppEvent, Ctx};
use crate::term::input::KeyEvent;
use crate::term::style::{Color, Style};
use crate::ui::layout::{El, col, row, styled};
use crate::ui::text_input::{Edit, TextInput};

/// Each kind as the runtime names it and as the panel shows it.
const KINDS: [(&str, &str); 3] = [
    ("feedback", "Feedback"),
    ("feature_request", "Feature request"),
    ("problem", "Bug report"),
];

pub enum Msg {
    Done(Result<(), String>),
}

pub struct FeedbackPanel {
    kind: usize,
    text: TextInput,
    sending: bool,
    error: Option<String>,
}

impl FeedbackPanel {
    pub fn open() -> FeedbackPanel {
        FeedbackPanel {
            kind: 0,
            text: TextInput::default(),
            sending: false,
            error: None,
        }
    }

    pub fn on_msg(&mut self, msg: Msg, ctx: &Ctx) -> PanelAction {
        let Msg::Done(result) = msg;
        self.sending = false;
        match result {
            Ok(()) => {
                ctx.send(AppEvent::System("Feedback sent to the Prism team.".into()));
                PanelAction::Close
            }
            Err(e) => {
                self.error = Some(e);
                PanelAction::None
            }
        }
    }

    pub fn handle_key(&mut self, ev: &KeyEvent, ctx: &Ctx) -> PanelAction {
        if self.sending {
            return PanelAction::None;
        }
        let k = &ev.key;
        if k.escape {
            return PanelAction::Close;
        }
        if k.tab {
            self.kind = (self.kind + if k.shift { KINDS.len() - 1 } else { 1 }) % KINDS.len();
            return PanelAction::None;
        }
        if self.text.handle(ev, true, None) == Edit::Submit {
            self.send(ctx);
        }
        PanelAction::None
    }

    fn send(&mut self, ctx: &Ctx) {
        // The runtime checks the text and says what is wrong with it.
        let text = self.text.value.trim().to_string();
        self.sending = true;
        self.error = None;
        let api = ctx.api.clone();
        let kind = KINDS[self.kind].0;
        spawn_request(
            ctx,
            async move {
                api.send_feedback(kind, &text)
                    .await
                    .map_err(|e| e.detail_or_message())
            },
            |result| PanelMsg::Feedback(Msg::Done(result)),
        );
    }

    pub fn view(&self) -> El {
        let label = |text: &str| {
            row(vec![styled(text.to_string(), Style::new().dim())])
                .width(10)
                .el()
        };
        let mut kinds = Vec::new();
        for (i, (_, name)) in KINDS.iter().enumerate() {
            if i > 0 {
                kinds.push(styled(" · ", Style::new().dim()));
            }
            let style = if i == self.kind {
                Style::new().fg(Color::Cyan).bold()
            } else {
                Style::new().dim()
            };
            kinds.push(styled(name.to_string(), style));
        }
        let mut kind_row = vec![label("Kind")];
        kind_row.extend(kinds);
        let children = vec![
            styled(
                "Send feedback to the Prism team",
                Style::new().bold().fg(Color::Cyan),
            ),
            row(kind_row).margin_top(1).el(),
            row(vec![
                label("Message"),
                self.text.view(!self.sending, true).el(),
            ])
            .el(),
            col(vec![styled(
                "The Prism team reads it but does not reply. Leave out secrets, personal data and customer data.",
                Style::new().dim(),
            )])
            .margin_top(1)
            .el(),
        ];
        let hint = if self.sending {
            "sending…"
        } else {
            "tab to change the kind · enter to send · esc to close"
        };
        framed(children, self.error.as_deref(), hint)
    }
}
