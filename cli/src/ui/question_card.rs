//! A question card the agent asked (a `question_card` block): its line in the
//! conversation, and the panel that answers it in place of the composer, one
//! question at a time. `docs/websocket-protocol.md` is the block's contract.

use serde_json::{Value, json};

use crate::api::{opt_s, s};

use crate::term::input::KeyEvent;
use crate::term::style::Style;
use crate::term::text::{Line, Span, wrap_lines};
use crate::term::theme::{self, theme};
use crate::ui::text_input::{Edit, TextInput};
use crate::ui::tool_call::fit;

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub text: String,
    pub options: Vec<Choice>,
    pub recommended: Option<String>,
    pub allow_other: bool,
    pub multi_select: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub status: String,
    pub intro: Option<String>,
    pub questions: Vec<Question>,
    /// Per question, the chosen options and the typed answer, once answered.
    pub answers: Vec<(Vec<usize>, Option<String>)>,
    pub answered_by: Option<String>,
}

impl Card {
    pub fn waiting(&self) -> bool {
        self.status == "waiting"
    }
}

/// The message's `question_card` block.
pub fn card_of(message: &crate::protocol::TuiMessage) -> Option<Card> {
    let block = message
        .blocks
        .as_array()?
        .iter()
        .find(|b| b.get("type").and_then(Value::as_str) == Some("question_card"))?;
    let questions = block
        .get("questions")?
        .as_array()?
        .iter()
        .map(|q| Question {
            text: s(q, "text"),
            options: q
                .get("options")
                .and_then(Value::as_array)
                .map(|o| {
                    o.iter()
                        .map(|c| Choice {
                            label: s(c, "label"),
                            detail: opt_s(c, "detail"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            recommended: opt_s(q, "recommended"),
            allow_other: q
                .get("allowOther")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            multi_select: q
                .get("multiSelect")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
        .collect();
    let answers = block
        .get("answers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|ans| {
                    let options = ans
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|o| {
                            o.iter()
                                .filter_map(|i| i.as_u64().map(|i| i as usize))
                                .collect()
                        })
                        .unwrap_or_default();
                    (options, opt_s(ans, "other"))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Card {
        id: opt_s(block, "id")?,
        status: opt_s(block, "status").unwrap_or_else(|| "waiting".into()),
        intro: opt_s(block, "intro"),
        questions,
        answers,
        answered_by: block
            .get("answeredBy")
            .and_then(|b| b.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// The card in the conversation: its intro and a note while it waits, the answers once given.
pub fn transcript_lines(card: &Card, width: usize) -> Vec<Line> {
    let mut out = Vec::new();
    if let Some(intro) = &card.intro {
        out.extend(wrap_lines(&[Line::plain(intro.clone())], width));
    }
    match card.status.as_str() {
        "waiting" => {
            let n = card.questions.len();
            let what = if n == 1 {
                "1 question".to_string()
            } else {
                format!("{n} questions")
            };
            out.push(Line::from_spans(vec![
                Span::new("? ", theme::accent().bold()),
                Span::new(format!("{what} for you below"), theme::dim()),
            ]));
        }
        "answered_in_chat" => out.push(Line::styled("Answered in the chat", theme::dim())),
        _ => {
            for (i, q) in card.questions.iter().enumerate() {
                out.push(Line::styled(fit(&q.text, width), theme::dim()));
                let (chosen, other) = card.answers.get(i).cloned().unwrap_or_default();
                let mut labels: Vec<String> = chosen
                    .iter()
                    .filter_map(|c| q.options.get(*c).map(|o| o.label.clone()))
                    .collect();
                labels.extend(other);
                let answer = if labels.is_empty() {
                    "(skipped)".to_string()
                } else {
                    labels.join(", ")
                };
                out.push(Line::from_spans(vec![
                    Span::new("✓ ", theme::ok()),
                    Span::new(fit(&answer, width.saturating_sub(2)), Style::new().bold()),
                ]));
            }
            if let Some(by) = &card.answered_by {
                out.push(Line::styled(format!("answered by {by}"), theme::faint()));
            }
        }
    }
    out
}

/// What a key did to the panel.
#[derive(Debug, PartialEq)]
pub enum PanelKey {
    None,
    /// Every question has an answer: post them.
    Submit(Value),
    /// Esc: leave the card to be answered in the chat.
    Dismiss,
}

/// The panel that answers a waiting card.
pub struct QuestionPanel {
    pub card: Card,
    question: usize,
    cursor: usize,
    /// Per question, the options picked.
    picked: Vec<Vec<usize>>,
    /// Per question, the typed answer.
    other: Vec<TextInput>,
    typing: bool,
    pub sending: bool,
}

impl QuestionPanel {
    pub fn new(card: Card) -> QuestionPanel {
        let n = card.questions.len();
        let cursor = card
            .questions
            .first()
            .and_then(|q| {
                q.recommended
                    .as_ref()
                    .and_then(|r| q.options.iter().position(|o| &o.label == r))
            })
            .unwrap_or(0);
        QuestionPanel {
            card,
            question: 0,
            cursor,
            picked: vec![Vec::new(); n],
            other: (0..n).map(|_| TextInput::default()).collect(),
            typing: false,
            sending: false,
        }
    }

    fn current(&self) -> &Question {
        &self.card.questions[self.question]
    }

    /// The rows: the options, then "Something else…" when the question takes a typed answer.
    fn rows(&self) -> usize {
        self.current().options.len() + usize::from(self.current().allow_other)
    }

    fn other_row(&self) -> Option<usize> {
        self.current()
            .allow_other
            .then(|| self.current().options.len())
    }

    fn answers(&self) -> Value {
        let answers: Vec<Value> = (0..self.card.questions.len())
            .map(|i| {
                let other = self.other[i].value.trim();
                let mut answer = json!({ "options": self.picked[i] });
                if !other.is_empty() {
                    answer["other"] = json!(other);
                }
                answer
            })
            .collect();
        json!({ "answers": answers })
    }

    fn answered(&self, i: usize) -> bool {
        !self.picked[i].is_empty() || !self.other[i].value.trim().is_empty()
    }

    /// Move on after an answer: the next question, or the post when this was the last.
    fn advance(&mut self) -> PanelKey {
        if self.question + 1 < self.card.questions.len() {
            self.question += 1;
            let q = self.current();
            self.cursor = q
                .recommended
                .as_ref()
                .and_then(|r| q.options.iter().position(|o| &o.label == r))
                .unwrap_or(0);
            return PanelKey::None;
        }
        if (0..self.card.questions.len()).any(|i| self.answered(i)) {
            return PanelKey::Submit(self.answers());
        }
        PanelKey::None
    }

    pub fn handle_key(&mut self, ev: &KeyEvent) -> PanelKey {
        if self.sending {
            return PanelKey::None;
        }
        let k = &ev.key;
        if self.typing {
            if k.escape {
                self.typing = false;
                return PanelKey::None;
            }
            if let Edit::Submit = self.other[self.question].handle(ev, true, None) {
                self.typing = false;
                if !self.current().multi_select {
                    self.picked[self.question].clear();
                }
                return self.advance();
            }
            return PanelKey::None;
        }
        if k.escape {
            return PanelKey::Dismiss;
        }
        let rows = self.rows();
        if k.up {
            self.cursor = (self.cursor + rows - 1) % rows;
        } else if k.down || k.tab {
            self.cursor = (self.cursor + 1) % rows;
        } else if let Some(n) = ev.input.chars().next().and_then(|c| c.to_digit(10))
            && (1..=rows as u32).contains(&n)
            && ev.input.chars().count() == 1
        {
            self.cursor = n as usize - 1;
            return self.choose();
        } else if ev.input == " "
            && self.current().multi_select
            && Some(self.cursor) != self.other_row()
        {
            self.toggle(self.cursor);
        } else if k.ret {
            if self.current().multi_select && Some(self.cursor) != self.other_row() {
                if self.picked[self.question].is_empty() {
                    self.toggle(self.cursor);
                }
                return self.advance();
            }
            return self.choose();
        }
        PanelKey::None
    }

    fn toggle(&mut self, option: usize) {
        let picked = &mut self.picked[self.question];
        match picked.iter().position(|p| *p == option) {
            Some(at) => {
                picked.remove(at);
            }
            None => picked.push(option),
        }
    }

    fn choose(&mut self) -> PanelKey {
        if Some(self.cursor) == self.other_row() {
            self.typing = true;
            return PanelKey::None;
        }
        if self.current().multi_select {
            self.toggle(self.cursor);
            return PanelKey::None;
        }
        self.picked[self.question] = vec![self.cursor];
        self.other[self.question].set_value("");
        self.advance()
    }

    /// The panel's lines at `width`, on the card tint, with a bar on the left.
    pub fn view(&self, agent_name: &str, width: usize) -> Vec<Line> {
        let q = self.current();
        let t = theme();
        let n = self.card.questions.len();
        let inner = width.saturating_sub(4);
        let mut body: Vec<(Line, bool)> = Vec::new();
        let mut head = Line::from_spans(vec![Span::new(
            format!("{agent_name} asks"),
            theme::accent().bold(),
        )]);
        if n > 1 {
            head.push(Span::new(" · ", theme::faint()));
            head.push(Span::new(
                format!("{} of {n}", self.question + 1),
                theme::dim(),
            ));
        }
        body.push((head, false));
        for line in wrap_lines(&[Line::styled(q.text.clone(), Style::new().bold())], inner) {
            body.push((line, false));
        }
        body.push((Line::new(), false));
        for (i, option) in q.options.iter().enumerate() {
            let selected = i == self.cursor && !self.typing;
            let picked = self.picked[self.question].contains(&i);
            let mark = if q.multi_select {
                if picked { "[x] " } else { "[ ] " }
            } else {
                ""
            };
            let mut line = Line::from_spans(vec![
                Span::new(if selected { "▸" } else { " " }, theme::accent().bold()),
                Span::new(format!(" {} ", i + 1), theme::dim()),
                Span::new(
                    format!("{mark}{}", option.label),
                    if selected {
                        Style::new().bold()
                    } else {
                        Style::new()
                    },
                ),
            ]);
            if let Some(detail) = &option.detail {
                line.push(Span::new(format!("  {detail}"), theme::dim()));
            }
            if q.recommended.as_deref() == Some(option.label.as_str()) {
                let tag = "recommended";
                let pad = inner.saturating_sub(line.width() + tag.len() + 1);
                line.push(Span::plain(" ".repeat(pad.max(1))));
                line.push(Span::new(tag, theme::ok()));
            }
            body.push((line, selected));
        }
        if let Some(row) = self.other_row() {
            let selected = row == self.cursor;
            let typed = &self.other[self.question];
            let mut line = Line::from_spans(vec![
                Span::new(if selected { "▸" } else { " " }, theme::accent().bold()),
                Span::new(format!(" {} ", row + 1), theme::dim()),
            ]);
            if self.typing {
                line.push(Span::plain(typed.value.clone()));
                line.push(Span::new(" ", Style::new().inverse()));
            } else if typed.value.is_empty() {
                line.push(Span::new(
                    "Something else…",
                    if selected {
                        Style::new().bold()
                    } else {
                        Style::new()
                    },
                ));
                line.push(Span::new("  type your own answer", theme::dim()));
            } else {
                line.push(Span::new(typed.value.clone(), Style::new().bold()));
            }
            body.push((line, selected && !self.typing));
        }
        if self.sending {
            body.push((Line::new(), false));
            body.push((Line::styled("Sending your answers…", theme::dim()), false));
        }
        body.into_iter()
            .map(|(l, selected)| {
                let mut line =
                    Line::from_spans(vec![Span::new("▌", theme::accent()), Span::plain(" ")]);
                line.append(l);
                let pad = width.saturating_sub(line.width());
                line.push(Span::plain(" ".repeat(pad)));
                let bg = if selected { t.selected } else { t.card };
                if let Some(bg) = bg {
                    for span in &mut line.spans {
                        span.style.bg = Some(bg);
                    }
                }
                line
            })
            .collect()
    }

    /// The keys the footer names while the panel has the keyboard.
    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if self.typing {
            return vec![("enter", "answer"), ("esc", "back to the options")];
        }
        let n = self.rows();
        let pick = match n {
            2 => "1–2",
            3 => "1–3",
            4 => "1–4",
            _ => "1–5",
        };
        let mut hints = vec![("↑↓", "choose"), (pick, "pick")];
        if self.current().multi_select {
            hints.push(("space", "toggle"));
        }
        hints.push((
            "enter",
            if self.question + 1 < self.card.questions.len() {
                "next"
            } else {
                "send"
            },
        ));
        hints.push(("esc", "answer in chat"));
        hints
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::input::key_event;

    fn card() -> Card {
        card_of(
            &crate::protocol::coerce_message(&json!({
                "id": "m", "role": "AGENT", "content": "q",
                "blocks": [{
                    "type": "question_card", "id": "c1", "status": "waiting",
                    "questions": [
                        { "text": "Retries?", "options": [{ "label": "Three" }, { "label": "Five" }], "recommended": "Five", "allowOther": true },
                        { "text": "Page whom?", "options": [{ "label": "On-call" }, { "label": "Team" }] }
                    ]
                }]
            }))
            .unwrap(),
        )
        .unwrap()
    }

    fn key(s: &str) -> KeyEvent {
        key_event(s).unwrap()
    }

    #[test]
    fn starts_on_the_recommended_option() {
        let panel = QuestionPanel::new(card());
        let lines: Vec<String> = panel.view("Atlas", 60).iter().map(|l| l.text()).collect();
        assert!(lines[0].starts_with("▌ Atlas asks · 1 of 2"), "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("▌ ▸ 2 Five") && l.trim_end().ends_with("recommended")),
            "{lines:?}"
        );
    }

    #[test]
    fn number_keys_answer_and_the_last_answer_posts_them_all() {
        let mut panel = QuestionPanel::new(card());
        assert_eq!(panel.handle_key(&key("1")), PanelKey::None);
        assert_eq!(
            panel.handle_key(&key("2")),
            PanelKey::Submit(json!({ "answers": [{ "options": [0] }, { "options": [1] }] }))
        );
    }

    #[test]
    fn a_typed_answer_goes_in_other() {
        let mut panel = QuestionPanel::new(card());
        panel.handle_key(&key("3"));
        for ch in ["N", "o", "n", "e"] {
            panel.handle_key(&key(ch));
        }
        panel.handle_key(&key("\r"));
        let sent = panel.handle_key(&key("1"));
        assert_eq!(
            sent,
            PanelKey::Submit(
                json!({ "answers": [{ "options": [], "other": "None" }, { "options": [0] }] })
            )
        );
    }

    #[test]
    fn escape_leaves_the_card_to_the_chat() {
        let mut panel = QuestionPanel::new(card());
        assert_eq!(panel.handle_key(&key("\x1b")), PanelKey::Dismiss);
    }

    #[test]
    fn an_answered_card_shows_the_answers() {
        let mut c = card();
        c.status = "answered".into();
        c.answers = vec![(vec![1], None), (vec![], Some("Nobody".into()))];
        c.answered_by = Some("Ada".into());
        let lines: Vec<String> = transcript_lines(&c, 40).iter().map(|l| l.text()).collect();
        assert_eq!(
            lines,
            vec![
                "Retries?",
                "✓ Five",
                "Page whom?",
                "✓ Nobody",
                "answered by Ada"
            ]
        );
    }
}
