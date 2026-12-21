//! A question card the agent asked (a `question_card` block): its line in the
//! conversation, and the panel that answers it in place of the composer, one
//! question at a time. `docs/websocket-protocol.md` is the block's contract.

use serde_json::{Value, json};

use crate::api::{opt_s, s};

use crate::term::input::KeyEvent;
use crate::term::style::Style;
use crate::term::text::{
    Line, Span, hang, js_len, js_slice_to, split_lines, str_width, wrap_lines,
};
use crate::term::theme;
use crate::ui::card::card;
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
    /// The longest typed answer the card takes, in UTF-16 units as the web field counts.
    pub other_max_length: usize,
}

impl Card {
    pub fn waiting(&self) -> bool {
        self.status == "waiting"
    }
}

/// The message's `question_card` block. A card with no question, or with a question
/// that has no option and takes no typed answer, cannot be answered here, so its
/// message shows its `content`: the messages API stores blocks as a client sent them.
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
        .collect::<Vec<Question>>();
    if questions.is_empty()
        || questions
            .iter()
            .any(|q| q.options.is_empty() && !q.allow_other)
    {
        return None;
    }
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
        other_max_length: block
            .get("otherMaxLength")
            .and_then(Value::as_u64)
            .map_or(usize::MAX, |n| n as usize),
    })
}

/// The card in the conversation: its intro and a note while it waits (answered in
/// the panel, which Tab opens again after Escape), the answers once given.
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
                Span::new(format!("{what} waiting for your answer"), theme::dim()),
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
            let field = &mut self.other[self.question];
            let edit = field.handle(ev, true, None);
            // The card takes a typed answer up to its length, so typing stops there.
            if js_len(&field.value) > self.card.other_max_length {
                let kept = js_slice_to(&field.value, self.card.other_max_length).to_string();
                field.reset(&kept);
            }
            if edit == Edit::Submit {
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

    /// The panel's lines at `width`, on the card tint, with a bar on the left. Every
    /// row wraps inside the card, under its text.
    pub fn view(&self, agent_name: &str, width: usize) -> Vec<Line> {
        let q = self.current();
        let n = self.card.questions.len();
        let inner = width.saturating_sub(4);
        let mut body: Vec<(Line, bool)> = Vec::new();
        let mut head = Line::from_spans(vec![Span::new(
            format!("{} asks", fit(agent_name, inner.saturating_sub(16))),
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
        let bold_if = |on: bool| {
            if on {
                Style::new().bold()
            } else {
                Style::new()
            }
        };
        for (i, option) in q.options.iter().enumerate() {
            let selected = i == self.cursor && !self.typing;
            let picked = self.picked[self.question].contains(&i);
            let mark = if q.multi_select {
                if picked { "[x] " } else { "[ ] " }
            } else {
                ""
            };
            let mut text = Line::from_spans(vec![Span::new(
                format!("{mark}{}", option.label),
                bold_if(selected),
            )]);
            if let Some(detail) = &option.detail {
                text.push(Span::new(format!("  {detail}"), theme::dim()));
            }
            let lead = option_lead(selected, i);
            let room = inner.saturating_sub(str_width(&lead[0].text) + str_width(&lead[1].text));
            if q.recommended.as_deref() == Some(option.label.as_str()) {
                let tag = "recommended";
                if text.width() + 1 + tag.len() <= room {
                    let pad = room - text.width() - tag.len();
                    text.push(Span::plain(" ".repeat(pad)));
                } else {
                    text.push(Span::plain(" "));
                }
                text.push(Span::new(tag, theme::ok()));
            }
            for line in hang(&text, lead.to_vec(), Vec::new(), inner) {
                body.push((line, selected));
            }
        }
        if let Some(row) = self.other_row() {
            let selected = row == self.cursor;
            let typed = &self.other[self.question];
            let mut text = Line::new();
            if self.typing {
                text = typed.line(true, true);
            } else if typed.value.is_empty() {
                text.push(Span::new("Something else…", bold_if(selected)));
                text.push(Span::new("  type your own answer", theme::dim()));
            } else {
                text.push(Span::new(typed.value.clone(), Style::new().bold()));
            }
            // Each line of a typed answer starts a row, under the first line's text.
            let lead = option_lead(selected, row);
            let indent = str_width(&lead[0].text) + str_width(&lead[1].text);
            for (i, part) in split_lines(&text.spans).iter().enumerate() {
                let first = if i == 0 {
                    lead.to_vec()
                } else {
                    vec![Span::plain(" ".repeat(indent))]
                };
                for line in hang(part, first, Vec::new(), inner) {
                    body.push((line, selected && !self.typing));
                }
            }
        }
        if self.sending {
            body.push((Line::new(), false));
            body.push((Line::styled("Sending your answers…", theme::dim()), false));
        }
        card(body, width)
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

/// The cursor mark and the number before an option.
fn option_lead(selected: bool, row: usize) -> [Span; 2] {
    [
        Span::new(if selected { "▸" } else { " " }, theme::accent().bold()),
        Span::new(format!(" {} ", row + 1), theme::dim()),
    ]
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
                    "type": "question_card", "id": "c1", "status": "waiting", "otherMaxLength": 500,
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
    fn a_long_option_wraps_inside_the_card() {
        let mut c = card();
        c.questions[0].options[0].detail =
            Some("retry with a growing pause between attempts, up to three times".into());
        let panel = QuestionPanel::new(c);
        let lines = panel.view("Atlas", 40);
        assert!(
            lines.iter().all(|l| l.width() == 40),
            "{:?}",
            lines.iter().map(Line::text).collect::<Vec<_>>()
        );
        let text: Vec<String> = lines
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect();
        let at = text
            .iter()
            .position(|l| l.starts_with("▌   1 Three"))
            .unwrap();
        assert!(text[at + 1].starts_with("▌     "), "{text:?}");
    }

    #[test]
    fn a_typed_answer_stops_at_the_cards_length() {
        let mut c = card();
        c.other_max_length = 5;
        let mut panel = QuestionPanel::new(c);
        panel.handle_key(&key("3"));
        panel.handle_key(&key("abcdefgh"));
        panel.handle_key(&key("\r"));
        assert_eq!(
            panel.handle_key(&key("1")),
            PanelKey::Submit(
                json!({ "answers": [{ "options": [], "other": "abcde" }, { "options": [0] }] })
            )
        );
    }

    #[test]
    fn the_typed_answer_shows_its_cursor_where_it_is() {
        let mut panel = QuestionPanel::new(card());
        panel.handle_key(&key("3"));
        panel.handle_key(&key("abc"));
        panel.handle_key(&key("\x1b[D"));
        let line = panel
            .view("Atlas", 60)
            .into_iter()
            .find(|l| l.text().contains("abc"))
            .unwrap();
        let cursor: Vec<&str> = line
            .spans
            .iter()
            .filter(|s| s.style.inverse)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(cursor, ["c"]);
    }

    #[test]
    fn each_line_of_a_typed_answer_starts_a_row() {
        let mut panel = QuestionPanel::new(card());
        for k in ["3", "one", "\x1b[13;2u", "two"] {
            panel.handle_key(&key(k));
        }
        let rows: Vec<String> = panel
            .view("Atlas", 60)
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect();
        let at = rows.iter().position(|l| l == "▌ ▸ 3 one").unwrap();
        assert_eq!(rows[at + 1], "▌     two", "{rows:?}");
        panel.handle_key(&key("\r"));
        assert_eq!(
            panel.handle_key(&key("1")),
            PanelKey::Submit(
                json!({ "answers": [{ "options": [], "other": "one\ntwo" }, { "options": [0] }] })
            )
        );
    }

    #[test]
    fn a_card_that_cannot_be_answered_is_left_to_the_text() {
        let of = |questions: Value| {
            card_of(
                &crate::protocol::coerce_message(&json!({
                    "id": "m", "role": "AGENT", "content": "q",
                    "blocks": [{ "type": "question_card", "id": "c", "status": "waiting", "questions": questions }]
                }))
                .unwrap(),
            )
        };
        assert!(of(json!([])).is_none());
        assert!(of(json!([{ "text": "Why?", "options": [] }])).is_none());
        assert!(of(json!([{ "text": "Why?", "options": [], "allowOther": true }])).is_some());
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
