//! The conversation: the newest 50 entries. Your messages sit on a tinted band,
//! the agent's text starts with `◆` after the model's thinking, each tool call is a
//! row under the text that made it (thinking and calls in full with Ctrl+O), and each
//! finished turn ends with a `◇` line.

use std::rc::Rc;

use chrono::{DateTime, Local};

use super::context_report::{CONTEXT_REPORT, report_lines};
use super::layout::{El, col};
use super::render_cache::{CACHED_MESSAGES, ImageStore, MarkdownCache};
use super::tool_call::{call_rows, count, fit, parse_calls};
use super::usage_report::{USAGE_REPORT, report_lines as usage_report_lines};
use crate::attachments::format_file_size;
use crate::images::bitmap::{MAX_IMAGE_ROWS, image_columns};
use crate::images::graphics::{Cell, TerminalGraphics};
use crate::markdown::MessagePart;
use crate::protocol::{AttachmentMeta, Role, TuiMessage, Viewer};
use crate::shell_command::parse_shell_record;
use crate::term::style::Style;
use crate::term::text::{self, Line, Span, str_width, wrap_lines};
use crate::term::theme::{self, theme};
use crate::transcript::ChatEntry;
use crate::ui::generated_ui;
use crate::ui::question_card;
use crate::ui::reasoning;

/// A cell when the terminal did not report its size: twice as tall as wide.
pub const DEFAULT_CELL: Cell = Cell {
    width: 10,
    height: 20,
};

/// What a system line is, by the `triggeredBy` this client gives it.
pub const TURN_END: &str = "TURN_END";
pub const TURN_FAILED: &str = "TURN_FAILED";

/// A line this client adds when a turn ends: how it went, not a message of the conversation.
pub fn is_turn_marker(message: &TuiMessage) -> bool {
    message.role == Role::System && matches!(message.triggered_by.as_str(), TURN_END | TURN_FAILED)
}

/// The newest entries the conversation draws.
pub const SHOWN_ENTRIES: usize = 50;
/// The tool rows a message shows before `+ N more`.
const MAX_CALL_ROWS: usize = 6;
/// The columns left of every message body: a margin, the glyph and a space.
const GUTTER: usize = 3;

pub struct Screen<'a> {
    pub columns: usize,
    pub rows: usize,
    pub graphics: TerminalGraphics,
    pub images: &'a ImageStore,
    pub markdown: &'a MarkdownCache,
    pub rows_cache: &'a RowCache,
}

/// What a laid-out message row depends on.
#[derive(PartialEq)]
struct RowKey {
    entry: ChatEntry,
    expanded: bool,
    width: usize,
    label: String,
    focus: Option<usize>,
    /// The theme the rows were drawn in.
    theme: u64,
}

/// Laid-out message rows, kept while nothing they show changes, so a frame that only
/// moves the spinner lays out no message again.
#[derive(Default)]
pub struct RowCache {
    rows: std::cell::RefCell<std::collections::HashMap<String, (RowKey, Rc<Vec<Line>>)>>,
}

impl RowCache {
    fn get(&self, key: &RowKey) -> Option<Rc<Vec<Line>>> {
        let rows = self.rows.borrow();
        let (cached, lines) = rows.get(&key.entry.message.id)?;
        (cached == key).then(|| lines.clone())
    }

    fn put(&self, key: RowKey, lines: Rc<Vec<Line>>) {
        let mut rows = self.rows.borrow_mut();
        if rows.len() >= CACHED_MESSAGES {
            rows.clear();
        }
        rows.insert(key.entry.message.id.clone(), (key, lines));
    }
}

/// "You", unless someone else wrote it: another person, or another agent.
pub fn user_label(message: &TuiMessage, me: Option<&Viewer>) -> String {
    if message.triggered_by == "AGENT_MESSAGE" {
        let name = message
            .sender_name
            .clone()
            .or(message.sender_id.clone())
            .unwrap_or_else(|| "Agent".into());
        return if message.agent_message_kind.as_deref() == Some("notice") {
            name
        } else {
            format!("{name} · Agent")
        };
    }
    let Some(me) = me else { return "You".into() };
    let Some(sender) = &message.sender_id else {
        return "You".into();
    };
    if me.id.as_ref() == Some(sender) {
        return "You".into();
    }
    message
        .sender_name
        .clone()
        .unwrap_or_else(|| sender.clone())
}

/// `line` padded with spaces to `width`, all of it on `bg` when the theme tints.
fn on_band(mut line: Line, width: usize, bg: Option<crate::term::style::Color>) -> Line {
    let Some(bg) = bg else { return line };
    let pad = width.saturating_sub(line.width());
    line.push(Span::plain(" ".repeat(pad)));
    for span in &mut line.spans {
        span.style.bg = Some(bg);
    }
    line
}

/// Lines wrapped after `first`; each later row, a line of the text or a wrapped part
/// of one, starts with `bar`, when given, and lines up under the first. A line keeps
/// its own indentation.
fn hang(lines: Vec<Line>, first: Vec<Span>, bar: Option<Span>, width: usize) -> Vec<Line> {
    let rest: Vec<Span> = bar.into_iter().collect();
    lines
        .iter()
        .enumerate()
        .flat_map(|(i, line)| {
            let lead = if i == 0 { first.clone() } else { rest.clone() };
            let indent: usize = first.iter().map(|s| str_width(&s.text)).sum();
            let mut lead = Line::from_spans(lead);
            lead.pad_to(indent);
            text::hang(line, lead.spans, rest.clone(), width)
        })
        .collect()
}

fn indent(lines: Vec<Line>, by: usize) -> Vec<Line> {
    lines
        .into_iter()
        .map(|l| {
            if l.is_empty() {
                return l;
            }
            let mut out = Line::plain(" ".repeat(by));
            out.append(l);
            out
        })
        .collect()
}

/// A stored time as the clock reads it here: `09:30`, or `Mon 09:30` before today.
fn clock(created_at: &str) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(created_at) else {
        return String::new();
    };
    let at = at.with_timezone(&Local);
    if at.date_naive() == Local::now().date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%a %H:%M").to_string()
    }
}

/// The message's files at `width`, after a margin of `by`: one row each, wrapped, then
/// the `/save` hint under an agent's.
fn attachment_lines(
    attachments: &[AttachmentMeta],
    is_agent: bool,
    by: usize,
    width: usize,
) -> Vec<Line> {
    let margin = || vec![Span::plain(" ".repeat(by))];
    let mut out: Vec<Line> = attachments
        .iter()
        .filter(|a| !a.inline)
        .flat_map(|a| {
            let size = if a.expired {
                "expired".to_string()
            } else {
                format_file_size(a.size_bytes)
            };
            let file = Line::styled(format!("{} ({size})", a.filename), theme::info());
            let mut lead = margin();
            lead.push(Span::new("📎 ", theme::info()));
            text::hang(&file, lead, margin(), width)
        })
        .collect();
    if is_agent && !out.is_empty() {
        let mut hint = Line::from_spans(margin());
        hint.push(Span::new("/save", theme::accent()));
        hint.push(Span::new(" to download", theme::dim()));
        out.push(hint);
    }
    out
}

/// Why the runtime refused the message, after a margin of `by`, wrapped to `width`.
fn failed_lines(failed: &str, by: usize, width: usize) -> Vec<Line> {
    text::hang(
        &Line::styled(failed.to_string(), theme::err()),
        vec![
            Span::plain(" ".repeat(by)),
            Span::new("✗ not sent: ", theme::err()),
        ],
        Vec::new(),
        width,
    )
}

fn agent_body(message: &TuiMessage, screen: &Screen<'_>, width: usize) -> Vec<Line> {
    if !screen.graphics.kitty {
        return screen
            .markdown
            .lines(&message.id, &message.content, width)
            .to_vec();
    }
    let mut out = Vec::new();
    for part in screen
        .markdown
        .parts(&message.id, &message.content, width)
        .iter()
    {
        match part {
            MessagePart::Text(lines) => out.extend(lines.iter().cloned()),
            MessagePart::Image { href, alt } => out.extend(inline_image(
                href,
                alt,
                message.attachments.as_deref(),
                screen,
                // The chat column, which is narrower than the terminal beside the `/diff` panel.
                image_columns(screen.columns).min(width as u32),
            )),
        }
    }
    out
}

/// An `attachment:<id>` image of the message, at most `max_cols` wide, on a terminal
/// with kitty graphics.
fn inline_image(
    href: &str,
    alt: &str,
    attachments: Option<&[AttachmentMeta]>,
    screen: &Screen<'_>,
    max_cols: u32,
) -> Vec<Line> {
    let max_rows = MAX_IMAGE_ROWS.min(4.max((screen.rows / 2) as u32));
    let id = href.strip_prefix("attachment:");
    let attachment = id.and_then(|id| attachments?.iter().find(|a| a.id == id && a.inline));
    if attachment.is_some_and(|a| a.expired) {
        return vec![Line::styled(
            format!("[image: {alt} · expired]"),
            theme::dim(),
        )];
    }
    if let Some(a) = attachment {
        let cell = screen.graphics.cell.unwrap_or(DEFAULT_CELL);
        if let Some(lines) = screen.images.placeholder(a, cell, max_cols, max_rows) {
            return lines;
        }
    }
    let style = if attachment.is_some() {
        theme::dim()
    } else {
        Style::default()
    };
    vec![Line::styled(format!("[image: {alt}]"), style)]
}

/// Drop blank lines at both ends, which the markdown renderer leaves between blocks.
fn trim_blank(mut lines: Vec<Line>) -> Vec<Line> {
    let blank = |l: &Line| l.spans.iter().all(|s| s.text.trim().is_empty());
    while lines.first().is_some_and(blank) {
        lines.remove(0);
    }
    while lines.last().is_some_and(blank) {
        lines.pop();
    }
    lines
}

fn user_row(entry: &ChatEntry, label: &str, width: usize) -> Vec<Line> {
    let message = &entry.message;
    let t = theme();
    let mut out = Vec::new();
    if let Some(run) = parse_shell_record(&message.content) {
        let first = vec![
            Span::new("▌", theme::accent()),
            Span::new("$ ", theme::accent().bold()),
        ];
        let command = vec![Line::styled(run.command.clone(), Style::new().bold())];
        out.extend(
            hang(command, first, Some(Span::new("▌", theme::accent())), width)
                .into_iter()
                .map(|l| on_band(l, width, t.band)),
        );
        let lines: Vec<&str> = run.output.lines().collect();
        let shown = lines.len().min(12);
        for l in &lines[..shown] {
            out.push(Line::from_spans(vec![
                Span::plain("   "),
                Span::new("│ ", theme::faint()),
                Span::new(fit(l, width.saturating_sub(GUTTER + 2)), theme::dim()),
            ]));
        }
        if lines.len() > shown {
            out.push(Line::from_spans(vec![
                Span::plain("   "),
                Span::new("│ ", theme::faint()),
                Span::new(
                    format!("⋯ {}", count(lines.len() - shown, "more line")),
                    theme::faint().italic(),
                ),
            ]));
        }
        let style = if run.exit_code == 0 {
            theme::ok()
        } else {
            theme::err()
        };
        out.push(Line::from_spans(vec![
            Span::plain("   "),
            Span::new("⎿ ", theme::faint()),
            Span::new(format!("exit {}", run.exit_code), style),
        ]));
    } else {
        let (bar, lead) = if label == "You" {
            (
                Span::new("▌", theme::accent()),
                vec![Span::new("› ", theme::accent().bold())],
            )
        } else {
            (
                Span::new("▌", theme::other()),
                vec![
                    Span::new(label.to_string(), theme::other().bold()),
                    Span::new(" › ", theme::other()),
                ],
            )
        };
        let mut first = vec![bar.clone()];
        first.extend(lead);
        let text: Vec<Line> = message.content.lines().map(Line::plain).collect();
        let text = if text.is_empty() {
            vec![Line::new()]
        } else {
            text
        };
        out.extend(
            hang(text, first, Some(bar), width)
                .into_iter()
                .map(|l| on_band(l, width, t.band)),
        );
    }
    if let Some(failed) = &entry.failed {
        out.extend(failed_lines(failed, 2, width));
    }
    if let Some(attachments) = message.attachments.as_ref() {
        out.extend(attachment_lines(attachments, false, 2, width));
    }
    out
}

fn agent_row(
    entry: &ChatEntry,
    agent_name: &str,
    expanded: bool,
    focus: Option<usize>,
    screen: &Screen<'_>,
    width: usize,
) -> Vec<Line> {
    let message = &entry.message;
    let body_width = width.saturating_sub(GUTTER + 1).max(20);
    let mut out = Vec::new();
    let source = match message.triggered_by.as_str() {
        "HEARTBEAT" => Some(vec![Span::new("♥ heartbeat", theme::accent())]),
        "CRON_TASK" => Some(vec![Span::new("◷ task", theme::dim())]),
        "WEBHOOK" => Some(vec![Span::new("↯ webhook", theme::dim())]),
        _ => None,
    };
    let glyph = Span::new(" ◆ ", theme::accent());
    let mut needs_glyph = true;
    if let Some(source) = source {
        let mut head = Line::from_spans(vec![
            glyph.clone(),
            Span::new(agent_name.to_string(), Style::new().bold()),
            Span::new(" · ", theme::faint()),
        ]);
        for s in source {
            head.push(s);
        }
        let time = clock(&message.created_at);
        let pad = width.saturating_sub(head.width() + str_width(&time) + 1);
        head.push(Span::plain(" ".repeat(pad)));
        head.push(Span::new(time, theme::faint()));
        out.push(head);
        needs_glyph = false;
    }
    // The thinking comes before the text it led to.
    let thinking = reasoning::rows(message, expanded, body_width);
    for (i, row) in wrap_lines(&thinking, body_width).into_iter().enumerate() {
        let lead = if i == 0 && needs_glyph {
            glyph.clone()
        } else {
            Span::plain(" ".repeat(GUTTER))
        };
        let mut l = Line::from_spans(vec![lead]);
        l.append(row);
        out.push(l);
    }
    needs_glyph &= out.is_empty();
    let body = if let Some(card) = question_card::card_of(message) {
        question_card::transcript_lines(&card, body_width)
    } else if let Some(ui) = generated_ui::block_of(message) {
        let image = |href: &str, alt: &str, width: usize| {
            if !screen.graphics.kitty {
                return vec![Line::styled(format!("[image: {alt}]"), theme::dim())];
            }
            let columns = width.min(image_columns(screen.columns) as usize) as u32;
            inline_image(href, alt, message.attachments.as_deref(), screen, columns)
        };
        generated_ui::lines(&ui, body_width, focus, &image)
    } else {
        trim_blank(agent_body(message, screen, body_width))
    };
    // A code line wider than the column wraps here, so the terminal never wraps it to column 0.
    for (i, line) in wrap_lines(&body, body_width).into_iter().enumerate() {
        let lead = if i == 0 && needs_glyph {
            glyph.clone()
        } else {
            Span::plain(" ".repeat(GUTTER))
        };
        let mut l = Line::from_spans(vec![lead]);
        l.append(line);
        out.push(l);
    }
    if let Some(attachments) = message.attachments.as_ref() {
        out.extend(attachment_lines(attachments, true, GUTTER, width));
    }
    let calls = parse_calls(&message.tool_calls);
    let shown = if expanded {
        calls.len()
    } else {
        calls.len().min(MAX_CALL_ROWS)
    };
    for (i, call) in calls.iter().take(shown).enumerate() {
        let mut rows = call_rows(call, body_width);
        if expanded {
            rows.truncate(1);
            rows.extend(indent(call.detail(body_width.saturating_sub(2)), 2));
            if i > 0 {
                out.push(Line::new());
            }
        }
        // A message of tool calls alone takes the glyph on its first row.
        let rows = if out.is_empty() && needs_glyph {
            let mut first = Line::from_spans(vec![glyph.clone()]);
            let mut rows = rows.into_iter();
            if let Some(r) = rows.next() {
                first.append(r);
            }
            std::iter::once(first)
                .chain(indent(rows.collect(), GUTTER))
                .collect()
        } else {
            indent(rows, GUTTER)
        };
        out.extend(rows);
    }
    if calls.len() > shown {
        out.push(Line::from_spans(vec![
            Span::plain(" ".repeat(GUTTER)),
            Span::new(
                format!(
                    "+ {} · ctrl+o to show",
                    count(calls.len() - shown, "more call")
                ),
                theme::faint(),
            ),
        ]));
    }
    if let Some(failed) = &entry.failed {
        out.extend(failed_lines(failed, GUTTER, width));
    }
    out
}

fn system_row(message: &TuiMessage, screen: &Screen<'_>, width: usize) -> Vec<Line> {
    let report = match message.triggered_by.as_str() {
        CONTEXT_REPORT => report_lines(message, screen, width.saturating_sub(GUTTER)),
        USAGE_REPORT => usage_report_lines(message, width.saturating_sub(GUTTER)),
        _ => None,
    };
    if let Some(lines) = report {
        let margin = " ".repeat(GUTTER);
        return lines
            .into_iter()
            .map(|line| {
                let mut out = Line::plain(margin.clone());
                out.append(line);
                out
            })
            .collect();
    }
    let (glyph, style) = match message.triggered_by.as_str() {
        TURN_END => (" ◇ ", theme::faint()),
        TURN_FAILED => (" ✗ ", theme::err()),
        _ => (" · ", theme::dim()),
    };
    let lines: Vec<Line> = message
        .content
        .lines()
        .map(|l| Line::styled(l.to_string(), style))
        .collect();
    let glyph_style = if message.triggered_by == TURN_FAILED {
        theme::err()
    } else {
        theme::faint()
    };
    hang(lines, vec![Span::new(glyph, glyph_style)], None, width)
}

fn message_row(
    agent_name: &str,
    label: &str,
    entry: &ChatEntry,
    expanded: bool,
    focus: Option<usize>,
    screen: &Screen<'_>,
    width: usize,
) -> Vec<Line> {
    match entry.message.role {
        Role::User => user_row(entry, label, width),
        Role::Agent => agent_row(entry, agent_name, expanded, focus, screen, width),
        Role::System => system_row(&entry.message, screen, width),
    }
}

pub struct MessageListProps<'a> {
    pub agent_name: &'a str,
    pub me: Option<&'a Viewer>,
    pub entries: &'a [ChatEntry],
    pub expanded_message_id: Option<&'a str>,
    /// The message whose buttons have the keyboard, and the button it is on.
    pub focus: Option<(&'a str, usize)>,
}

/// The conversation laid out at `width` columns.
pub fn message_list(p: MessageListProps<'_>, screen: &Screen<'_>, width: usize) -> El {
    let start = p.entries.len().saturating_sub(SHOWN_ENTRIES);
    let mut lines: Vec<Line> = Vec::new();
    for e in &p.entries[start..] {
        let expanded = Some(e.message.id.as_str()) == p.expanded_message_id;
        let focus = p
            .focus
            .filter(|(id, _)| *id == e.message.id)
            .map(|(_, at)| at);
        let label = if e.message.role == Role::User {
            user_label(&e.message, p.me)
        } else {
            p.agent_name.to_string()
        };
        // A row that places a picture changes when the picture arrives, so it is laid out every frame.
        let draws_images =
            screen.graphics.kitty && e.message.attachments.iter().flatten().any(|a| a.inline);
        let row = if draws_images {
            Rc::new(message_row(
                p.agent_name,
                &label,
                e,
                expanded,
                focus,
                screen,
                width,
            ))
        } else {
            let key = RowKey {
                entry: e.clone(),
                expanded,
                width,
                label: label.clone(),
                focus,
                theme: theme::revision(),
            };
            match screen.rows_cache.get(&key) {
                Some(lines) => lines,
                None => {
                    let lines = Rc::new(message_row(
                        p.agent_name,
                        &label,
                        e,
                        expanded,
                        focus,
                        screen,
                        width,
                    ));
                    screen.rows_cache.put(key, lines.clone());
                    lines
                }
            }
        };
        if row.is_empty() {
            continue;
        }
        lines.extend(row.iter().cloned());
        lines.push(Line::new());
    }
    col(vec![El::Raw(lines)]).el()
}

/// The rows of one entry, laid out on their own.
#[cfg(test)]
pub fn entry_lines(
    entry: &ChatEntry,
    agent_name: &str,
    screen: &Screen<'_>,
    width: usize,
) -> Vec<Line> {
    let label = user_label(&entry.message, None);
    message_row(agent_name, &label, entry, false, None, screen, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn screen_parts() -> (ImageStore, MarkdownCache, RowCache) {
        (
            ImageStore::new(),
            MarkdownCache::default(),
            RowCache::default(),
        )
    }

    fn screen<'a>(parts: &'a (ImageStore, MarkdownCache, RowCache)) -> Screen<'a> {
        Screen {
            columns: 80,
            rows: 24,
            graphics: TerminalGraphics::TEXT,
            images: &parts.0,
            markdown: &parts.1,
            rows_cache: &parts.2,
        }
    }

    fn entry(v: Value) -> ChatEntry {
        ChatEntry {
            message: crate::protocol::coerce_message(&v).unwrap(),
            local: false,
            failed: None,
        }
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect()
    }

    #[test]
    fn your_message_sits_on_a_band_after_the_prompt_glyph() {
        let parts = screen_parts();
        let e = entry(json!({"id":"1","role":"USER","content":"hello there"}));
        assert_eq!(
            texts(&entry_lines(&e, "Atlas", &screen(&parts), 40)),
            vec!["▌› hello there"]
        );
    }

    #[test]
    fn the_agents_text_starts_with_its_glyph_and_its_calls_follow() {
        let parts = screen_parts();
        let e = entry(json!({
            "id":"2","role":"AGENT","content":"Done.",
            "toolCalls":[{"tool":"shell_exec","input":{"command":"ls"},"output":"{\"stdout\":\"a\\nb\",\"stderr\":\"\",\"exitCode\":0}","success":true}]
        }));
        assert_eq!(
            texts(&entry_lines(&e, "Atlas", &screen(&parts), 60)),
            vec![" ◆ Done.", "   ✓ Ran  ls", "     ⎿ exit 0 · 2 lines"]
        );
    }

    #[test]
    fn the_agents_thinking_comes_first_as_a_label_and_opens_in_full() {
        let parts = screen_parts();
        let e = entry(json!({
            "id":"7","role":"AGENT","content":"Done.",
            "blocks":[{"type":"reasoning","text":"List the files first."}],
            "toolCalls":[{"tool":"shell_exec","input":{"command":"ls"},"output":"{\"stdout\":\"a\",\"stderr\":\"\",\"exitCode\":0}","success":true}]
        }));
        assert_eq!(
            texts(&entry_lines(&e, "Atlas", &screen(&parts), 60)),
            vec![
                " ◆ ✻ Thinking",
                "   Done.",
                "   ✓ Ran  ls",
                "     ⎿ exit 0 · 1 line"
            ]
        );
        let label = user_label(&e.message, None);
        let open = message_row("Atlas", &label, &e, true, None, &screen(&parts), 60);
        assert_eq!(
            texts(&open)[..3],
            [" ◆ ✻ Thinking", "     List the files first.", "   Done."]
        );
    }

    #[test]
    fn a_heartbeat_post_names_its_source() {
        let parts = screen_parts();
        let e = entry(
            json!({"id":"3","role":"AGENT","content":"All clear.","triggeredBy":"HEARTBEAT","createdAt":"2026-11-30T09:30:00Z"}),
        );
        let lines = texts(&entry_lines(&e, "Atlas", &screen(&parts), 60));
        assert!(lines[0].starts_with(" ◆ Atlas · ♥ heartbeat"), "{lines:?}");
        assert_eq!(lines[1], "   All clear.");
    }

    #[test]
    fn your_lines_keep_their_indentation_and_wrapped_parts_line_up() {
        let parts = screen_parts();
        let e = entry(
            json!({"id":"1","role":"USER","content":"def f():\n    return 1\nalpha beta gamma delta"}),
        );
        assert_eq!(
            texts(&entry_lines(&e, "Atlas", &screen(&parts), 16)),
            vec![
                "▌› def f():",
                "▌      return 1",
                "▌  alpha beta",
                "▌  gamma delta"
            ]
        );
    }

    #[test]
    fn long_file_names_and_refusals_wrap_inside_the_row() {
        let parts = screen_parts();
        let mut e = entry(json!({
            "id":"2","role":"AGENT","content":"Done.",
            "attachments":[
                {"id":"a","filename":"quarterly-revenue-report-final-v2.pdf","mediaType":"application/pdf","sizeBytes":2048},
                {"id":"b","filename":"notes.txt","mediaType":"text/plain","sizeBytes":10}
            ]
        }));
        e.failed =
            Some("the runtime refused this message because it was far too long to keep".into());
        let lines = entry_lines(&e, "Atlas", &screen(&parts), 30);
        assert!(lines.iter().all(|l| l.width() <= 30), "{:?}", texts(&lines));
        let text = texts(&lines);
        assert!(
            text.iter().any(|l| l.starts_with("   📎 notes.txt")),
            "{text:?}"
        );
        assert!(text.iter().any(|l| l == "   /save to download"), "{text:?}");
        assert!(
            text.iter().any(|l| l.starts_with("   ✗ not sent: ")),
            "{text:?}"
        );
    }

    #[test]
    fn another_person_is_named_on_their_band() {
        let parts = screen_parts();
        let e = entry(
            json!({"id":"4","role":"USER","content":"Pause staging","senderId":"u2","senderName":"Ada"}),
        );
        let me = Viewer {
            id: Some("u1".into()),
            name: None,
        };
        let label = user_label(&e.message, Some(&me));
        let lines = user_row(&e, &label, 40);
        assert_eq!(texts(&lines), vec!["▌Ada › Pause staging"]);
        let _ = screen(&parts);
    }

    #[test]
    fn a_turn_end_line_is_quiet() {
        let parts = screen_parts();
        let e = entry(
            json!({"id":"5","role":"SYSTEM","content":"Worked 14s · 2 tool calls","triggeredBy":TURN_END}),
        );
        assert_eq!(
            texts(&entry_lines(&e, "Atlas", &screen(&parts), 60)),
            vec![" ◇ Worked 14s · 2 tool calls"]
        );
    }

    #[test]
    fn agent_replies_reach_the_terminal_without_escape_sequences() {
        let parts = screen_parts();
        let e = entry(json!({
            "id": "6",
            "role": "AGENT",
            "content": "copied \x1b]52;c;aGk=\x07 and \x1b]0;title\x1b\\ here\x07\x1bc",
        }));
        let out: String = entry_lines(&e, "Atlas", &screen(&parts), 80)
            .iter()
            .map(Line::encoded)
            .collect();
        assert!(out.contains("copied") && out.contains("here"), "{out:?}");
        assert!(!out.contains("52;") && !out.contains("]0;") && !out.contains('\x07'));
        assert!(!out.contains("\x1bc"));
    }

    #[test]
    fn labels_other_authors() {
        let mut m = crate::protocol::coerce_message(
            &json!({"id":"1","content":"x","role":"USER","senderId":"u2","senderName":"Ada"}),
        )
        .unwrap();
        let me = Viewer {
            id: Some("u1".into()),
            name: None,
        };
        assert_eq!(user_label(&m, Some(&me)), "Ada");
        assert_eq!(user_label(&m, None), "You");
        m.triggered_by = "AGENT_MESSAGE".into();
        assert_eq!(user_label(&m, Some(&me)), "Ada · Agent");
    }
}
