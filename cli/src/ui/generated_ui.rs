//! A UI the agent posted with `show_ui` (a `generated_ui` block), drawn in the
//! terminal: headings, text, fields, tables, charts, checklists, notes and buttons.
//! `docs/websocket-protocol.md` is the block's contract. A block of another version
//! is not drawn here, so its message shows its plain-text `content`.

use serde_json::{Map, Value};

use crate::markdown::render_markdown;
use crate::term::style::Style;
use crate::term::text::{Line, Span, hang, str_width, wrap_lines};
use crate::term::theme::{self, theme};
use crate::ui::tool_call::fit;

/// Draws an `Image` element: its `attachment:<id>` reference and alt text at a width.
pub type DrawImage<'a> = dyn Fn(&str, &str, usize) -> Vec<Line> + 'a;

pub struct GeneratedUi {
    pub id: String,
    root: String,
    elements: Map<String, Value>,
    /// The pressed button's label and who pressed it, once a button was pressed.
    pub pressed: Option<(String, Option<String>)>,
}

/// A button of the block: its element id and label.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub element_id: String,
    pub label: String,
    pub danger: bool,
}

/// The message's `generated_ui` block, when it holds one of version 1.
pub fn block_of(message: &crate::protocol::TuiMessage) -> Option<GeneratedUi> {
    let block = message
        .blocks
        .as_array()?
        .iter()
        .find(|b| b.get("type").and_then(Value::as_str) == Some("generated_ui"))?;
    if block.get("version").and_then(Value::as_i64) != Some(1) {
        return None;
    }
    let pressed = block.get("pressed").filter(|p| p.is_object()).map(|p| {
        let label = p
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let by = p
            .get("by")
            .and_then(|b| b.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        (label, by)
    });
    Some(GeneratedUi {
        id: block.get("id")?.as_str()?.to_string(),
        root: block.get("root")?.as_str()?.to_string(),
        elements: block.get("elements")?.as_object()?.clone(),
        pressed,
    })
}

fn prop<'a>(el: &'a Value, key: &str) -> Option<&'a Value> {
    el.get("props").and_then(|p| p.get(key))
}

fn prop_str(el: &Value, key: &str) -> String {
    prop(el, key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// A list of strings, each entry that is not a string read as empty.
fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| c.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn children(el: &Value) -> Vec<String> {
    el.get("children")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

impl GeneratedUi {
    /// The buttons that can still be pressed, in the order they are drawn.
    pub fn buttons(&self) -> Vec<Button> {
        if self.pressed.is_some() {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.collect_buttons(&self.root, &mut out);
        out
    }

    fn collect_buttons(&self, id: &str, out: &mut Vec<Button>) {
        let Some(el) = self.elements.get(id) else {
            return;
        };
        if el.get("type").and_then(Value::as_str) == Some("Button") {
            out.push(Button {
                element_id: id.to_string(),
                label: prop_str(el, "label"),
                danger: prop_str(el, "style") == "danger",
            });
        }
        for child in children(el) {
            self.collect_buttons(&child, out);
        }
    }

    fn draw(
        &self,
        id: &str,
        width: usize,
        focus: Option<usize>,
        image: &DrawImage<'_>,
        buttons: &mut usize,
        out: &mut Vec<Line>,
    ) {
        let Some(el) = self.elements.get(id) else {
            return;
        };
        let kind = el.get("type").and_then(Value::as_str).unwrap_or("");
        let gap = |out: &mut Vec<Line>| {
            if out.last().is_some_and(|l| !l.is_empty()) {
                out.push(Line::new());
            }
        };
        match kind {
            "Card" => {
                let title = prop_str(el, "title");
                if !title.is_empty() {
                    out.push(Line::styled(fit(&title, width), Style::new().bold()));
                }
                for child in children(el) {
                    self.draw(&child, width, focus, image, buttons, out);
                }
            }
            "Heading" => {
                gap(out);
                out.push(Line::styled(
                    fit(&prop_str(el, "text"), width),
                    Style::new().bold(),
                ));
            }
            "Text" => {
                gap(out);
                let mut lines = render_markdown(&prop_str(el, "text"), width);
                while lines.last().is_some_and(Line::is_empty) {
                    lines.pop();
                }
                out.extend(lines);
            }
            "Note" => {
                gap(out);
                let text = vec![Line::styled(prop_str(el, "text"), theme::dim().italic())];
                out.extend(wrap_lines(&text, width));
            }
            "Divider" => out.push(Line::styled("─".repeat(width.min(40)), theme::faint())),
            "Fields" => {
                gap(out);
                let fields = prop(el, "fields")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let text =
                    |f: &Value, k: &str| f.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let pairs: Vec<(String, String)> = fields
                    .iter()
                    .map(|f| (text(f, "label"), text(f, "value")))
                    .collect();
                let label_w = pairs
                    .iter()
                    .map(|(l, _)| str_width(l))
                    .max()
                    .unwrap_or(0)
                    .min(width / 3);
                // A value wraps under itself, so all of it can be read.
                for (label, value) in pairs {
                    let label = fit(&label, label_w);
                    let pad = label_w.saturating_sub(str_width(&label));
                    out.extend(hang(
                        &Line::plain(value),
                        vec![Span::new(
                            format!("{label}{}  ", " ".repeat(pad)),
                            theme::dim(),
                        )],
                        Vec::new(),
                        width,
                    ));
                }
            }
            "Table" => {
                gap(out);
                let columns: Vec<String> = strings(prop(el, "columns"));
                let rows: Vec<Vec<String>> = prop(el, "rows")
                    .and_then(Value::as_array)
                    .map(|rows| rows.iter().map(|r| strings(Some(r))).collect())
                    .unwrap_or_default();
                out.extend(table(&columns, &rows, width));
            }
            "Comparison" => {
                gap(out);
                let labels: Vec<String> = strings(prop(el, "rows"));
                let options = prop(el, "options")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut columns = vec![String::new()];
                columns.extend(options.iter().map(|o| {
                    o.get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                }));
                let rows: Vec<Vec<String>> = labels
                    .iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let mut row = vec![label.clone()];
                        row.extend(options.iter().map(|o| {
                            o.get("values")
                                .and_then(Value::as_array)
                                .and_then(|v| v.get(i))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string()
                        }));
                        row
                    })
                    .collect();
                out.extend(table(&columns, &rows, width));
            }
            "Checklist" => {
                gap(out);
                for item in prop(el, "items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                {
                    let done = item.get("done").and_then(Value::as_bool).unwrap_or(false);
                    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                    let (mark, style) = if done {
                        ("✓ ", theme::ok())
                    } else {
                        ("○ ", theme::faint())
                    };
                    out.extend(hang(
                        &Line::plain(text),
                        vec![Span::new(mark, style)],
                        Vec::new(),
                        width,
                    ));
                }
            }
            "Chart" => {
                gap(out);
                out.extend(chart(el, width));
            }
            "Image" => {
                gap(out);
                out.extend(image(
                    &prop_str(el, "attachment"),
                    &prop_str(el, "alt"),
                    width,
                ));
            }
            "Actions" => {
                gap(out);
                if let Some((label, by)) = &self.pressed {
                    let by = by
                        .as_deref()
                        .map(|n| format!(" · pressed by {n}"))
                        .unwrap_or_else(|| " · pressed".into());
                    out.push(Line::from_spans(vec![
                        Span::new("✓ ", theme::ok()),
                        Span::new(label.clone(), Style::new().bold()),
                        Span::new(by, theme::dim()),
                    ]));
                    return;
                }
                let mut line = Line::new();
                // A link has no key to open it, so each is its own row with its address.
                let mut links = Vec::new();
                for child in children(el) {
                    let Some(button) = self.elements.get(&child) else {
                        continue;
                    };
                    match button.get("type").and_then(Value::as_str) {
                        Some("Button") => {
                            *buttons += 1;
                            let selected = focus == Some(*buttons - 1);
                            let danger = prop_str(button, "style") == "danger";
                            let t = theme();
                            let mut style = if danger {
                                theme::err().bold()
                            } else {
                                Style::new()
                            };
                            if selected {
                                // Without tints the selected button is drawn in reverse.
                                style.bg = t.selected;
                                style.inverse = t.selected.is_none();
                                style.bold = true;
                            } else {
                                style.bg = t.band;
                            }
                            if !line.is_empty() {
                                line.push(Span::plain("  "));
                            }
                            let marker = if selected { "▸" } else { " " };
                            line.push(Span::new(
                                format!("{marker}{} {} ", *buttons, prop_str(button, "label")),
                                style,
                            ));
                        }
                        Some("LinkButton") => links.push(Line::from_spans(vec![
                            Span::new(format!("↗ {}", prop_str(button, "label")), theme::info()),
                            Span::new(format!("  {}", prop_str(button, "url")), theme::faint()),
                        ])),
                        _ => {}
                    }
                }
                if !line.is_empty() {
                    links.insert(0, line);
                }
                out.extend(wrap_lines(&links, width));
            }
            _ => {}
        }
    }
}

/// Columns sized to their widest cell, cut to share `width`, with a rule under the header.
fn table(columns: &[String], rows: &[Vec<String>], width: usize) -> Vec<Line> {
    let n = columns.len().max(1);
    let mut widths: Vec<usize> = (0..n)
        .map(|i| {
            rows.iter()
                .filter_map(|r| r.get(i))
                .chain(columns.get(i))
                .map(|c| str_width(c))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let gaps = 2 * n.saturating_sub(1);
    while widths.iter().sum::<usize>() + gaps > width {
        let Some((at, _)) = widths.iter().enumerate().max_by_key(|(_, w)| **w) else {
            break;
        };
        if widths[at] <= 4 {
            break;
        }
        widths[at] -= 1;
    }
    // A cell wraps inside its column, and the row takes as many lines as its tallest cell.
    let row_lines = |cells: &[String], style: Style| {
        let wrapped: Vec<Vec<Line>> = widths
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let cell = cells.get(i).map(String::as_str).unwrap_or("");
                wrap_lines(&[Line::plain(cell)], *w)
            })
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
        (0..height)
            .map(|r| {
                let mut line = Line::new();
                for (i, w) in widths.iter().enumerate() {
                    let cell = wrapped[i]
                        .get(r)
                        .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect::<String>());
                    let cell = cell.unwrap_or_default();
                    let pad = w.saturating_sub(str_width(&cell));
                    let sep = if i + 1 < n { "  " } else { "" };
                    line.push(Span::new(format!("{cell}{}{sep}", " ".repeat(pad)), style));
                }
                line
            })
            .collect::<Vec<Line>>()
    };
    let mut out = row_lines(columns, Style::new().bold());
    let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
    out.push(Line::styled(rule.join("  "), theme::faint()));
    for row in rows {
        out.extend(row_lines(row, Style::new()));
    }
    out
}

const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// A bar chart as one bar per category and series, a line or area chart as a
/// sparkline per series, a pie as one bar split by share with a legend.
fn chart(el: &Value, width: usize) -> Vec<Line> {
    let title = prop_str(el, "title");
    let kind = prop_str(el, "kind");
    let categories: Vec<String> = strings(prop(el, "categories"));
    let series: Vec<(String, Vec<f64>)> = prop(el, "series")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|s| {
                    let name = s
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let values = s
                        .get("values")
                        .and_then(Value::as_array)
                        .map(|v| v.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect())
                        .unwrap_or_default();
                    (name, values)
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = vec![Line::styled(title, theme::dim())];
    let number = |v: f64| crate::util::js_number(v);
    match kind.as_str() {
        "pie" => {
            let values = series.first().map(|s| s.1.clone()).unwrap_or_default();
            let total: f64 = values.iter().sum();
            let bar_w = width.min(48);
            let mut bar = Line::new();
            let shades = [
                theme::info(),
                theme::accent(),
                theme::ok(),
                theme::warn(),
                theme::other(),
            ];
            for (i, v) in values.iter().enumerate() {
                let cells = if total > 0.0 {
                    (v / total * bar_w as f64).round() as usize
                } else {
                    0
                };
                bar.push(Span::new("█".repeat(cells), shades[i % shades.len()]));
            }
            out.push(bar);
            for (i, (c, v)) in categories.iter().zip(&values).enumerate() {
                let share = if total > 0.0 { v / total * 100.0 } else { 0.0 };
                out.push(Line::from_spans(vec![
                    Span::new("■ ", shades[i % shades.len()]),
                    Span::plain(format!("{c} {}%", number(share.round()))),
                ]));
            }
        }
        "line" | "area" => {
            let label_w = series
                .iter()
                .map(|s| str_width(&s.0))
                .max()
                .unwrap_or(0)
                .min(16);
            for (name, values) in &series {
                let (lo, hi) = values
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
                let spark: String = values
                    .iter()
                    .map(|v| {
                        let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
                        SPARK[(t * 7.0).round() as usize]
                    })
                    .collect();
                let name = fit(name, label_w);
                let pad = label_w.saturating_sub(str_width(&name));
                out.push(Line::from_spans(vec![
                    Span::new(format!("{name}{}  ", " ".repeat(pad)), theme::dim()),
                    Span::new(spark, theme::info()),
                    Span::new(format!("  {}–{}", number(lo), number(hi)), theme::faint()),
                ]));
            }
            if let (Some(first), Some(last)) = (categories.first(), categories.last()) {
                out.push(Line::styled(
                    format!("{}{first} → {last}", " ".repeat(label_w + 2)),
                    theme::faint(),
                ));
            }
        }
        _ => {
            let label_w = categories
                .iter()
                .map(|c| str_width(c))
                .max()
                .unwrap_or(0)
                .min(20);
            let max = series
                .iter()
                .flat_map(|s| s.1.iter())
                .fold(0f64, |a, v| a.max(v.abs()));
            let bar_w = width.saturating_sub(label_w + 12).clamp(8, 48);
            let shades = [theme::info(), theme::accent(), theme::ok(), theme::warn()];
            for (i, c) in categories.iter().enumerate() {
                for (s, (name, values)) in series.iter().enumerate() {
                    let v = values.get(i).copied().unwrap_or(0.0);
                    let cells = if max > 0.0 {
                        (v.abs() / max * bar_w as f64).round() as usize
                    } else {
                        0
                    };
                    let label = if s == 0 {
                        fit(c, label_w)
                    } else {
                        String::new()
                    };
                    let pad = label_w.saturating_sub(str_width(&label));
                    let legend = if series.len() > 1 {
                        format!(" {name}")
                    } else {
                        String::new()
                    };
                    out.push(Line::from_spans(vec![
                        Span::new(format!("{label}{}  ", " ".repeat(pad)), theme::dim()),
                        Span::new("▇".repeat(cells.max(1)), shades[s % shades.len()]),
                        Span::new(format!(" {}{legend}", number(v)), theme::dim()),
                    ]));
                }
            }
        }
    }
    out
}

/// The block's lines at `width`, with the `focus`-th button selected and each image
/// drawn by `image`.
pub fn lines(
    ui: &GeneratedUi,
    width: usize,
    focus: Option<usize>,
    image: &DrawImage<'_>,
) -> Vec<Line> {
    let inner = width.saturating_sub(2);
    let mut body = Vec::new();
    let mut buttons = 0;
    ui.draw(&ui.root, inner, focus, image, &mut buttons, &mut body);
    while body.last().is_some_and(Line::is_empty) {
        body.pop();
    }
    let t = theme();
    body.into_iter()
        .map(|l| {
            let mut line = Line::from_spans(vec![Span::new("▌ ", theme::info())]);
            line.append(l);
            let pad = width.saturating_sub(line.width());
            line.push(Span::plain(" ".repeat(pad)));
            if let Some(bg) = t.card {
                for span in &mut line.spans {
                    if span.style.bg.is_none() {
                        span.style.bg = Some(bg);
                    }
                }
            }
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(block: Value) -> crate::protocol::TuiMessage {
        crate::protocol::coerce_message(
            &json!({"id":"m","role":"AGENT","content":"x","blocks":[block]}),
        )
        .unwrap()
    }

    fn sample(pressed: Option<Value>) -> Value {
        let mut block = json!({
            "type": "generated_ui", "version": 1, "id": "ui1", "root": "summary",
            "elements": {
                "summary": { "type": "Card", "props": { "title": "Deploys this week" }, "children": ["chart", "choose"] },
                "chart": { "type": "Chart", "props": { "kind": "bar", "title": "Deploys per day", "categories": ["Mon", "Tue"], "series": [{ "name": "prod", "values": [3, 6] }] } },
                "choose": { "type": "Actions", "children": ["roll-back", "keep"] },
                "roll-back": { "type": "Button", "props": { "label": "Roll back", "style": "danger" } },
                "keep": { "type": "Button", "props": { "label": "Keep it" } }
            }
        });
        if let Some(p) = pressed {
            block["pressed"] = p;
        }
        block
    }

    fn no_image(_: &str, alt: &str, _: usize) -> Vec<Line> {
        vec![Line::plain(format!("[image: {alt}]"))]
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect()
    }

    #[test]
    fn draws_a_card_with_a_chart_and_buttons() {
        let ui = block_of(&message(sample(None))).unwrap();
        let text = texts(&lines(&ui, 40, Some(1), &no_image));
        assert_eq!(text[0], "▌ Deploys this week");
        assert!(
            text.iter()
                .any(|l| l.starts_with("▌ Tue  ") && l.ends_with(" 6")),
            "{text:?}"
        );
        assert!(
            text.last().unwrap().contains(" 1 Roll back")
                && text.last().unwrap().contains("▸2 Keep it"),
            "{text:?}"
        );
        assert_eq!(ui.buttons().len(), 2);
    }

    #[test]
    fn a_pressed_block_names_the_button_and_takes_no_more_presses() {
        let ui = block_of(&message(sample(Some(
            json!({"elementId":"keep","label":"Keep it","by":{"id":"u","name":"Ada"}}),
        ))))
        .unwrap();
        assert!(ui.buttons().is_empty());
        assert_eq!(
            texts(&lines(&ui, 40, None, &no_image)).last().unwrap(),
            "▌ ✓ Keep it · pressed by Ada"
        );
    }

    #[test]
    fn links_show_their_address_and_images_go_to_the_drawer() {
        let ui = block_of(&message(json!({
            "type": "generated_ui", "version": 1, "id": "ui2", "root": "card",
            "elements": {
                "card": { "type": "Card", "props": {}, "children": ["pic", "act"] },
                "pic": { "type": "Image", "props": { "attachment": "attachment:a1", "alt": "chart" } },
                "act": { "type": "Actions", "children": ["ok", "docs"] },
                "ok": { "type": "Button", "props": { "label": "OK" } },
                "docs": { "type": "LinkButton", "props": { "label": "Docs", "url": "https://example.com/docs" } }
            }
        })))
        .unwrap();
        let drawn = std::cell::RefCell::new(Vec::new());
        let image = |href: &str, alt: &str, _: usize| {
            drawn.borrow_mut().push(href.to_string());
            vec![Line::plain(format!("<{alt}>"))]
        };
        let text = texts(&lines(&ui, 60, None, &image));
        assert_eq!(drawn.borrow().as_slice(), ["attachment:a1"]);
        assert!(text.contains(&"▌ <chart>".to_string()), "{text:?}");
        assert!(text.iter().any(|l| l.contains(" 1 OK")), "{text:?}");
        assert_eq!(text.last().unwrap(), "▌ ↗ Docs  https://example.com/docs");
    }

    #[test]
    fn long_values_wrap_instead_of_being_cut() {
        let ui = block_of(&message(json!({
            "type": "generated_ui", "version": 1, "id": "ui3", "root": "card",
            "elements": {
                "card": { "type": "Card", "props": {}, "children": ["f", "t", "c"] },
                "f": { "type": "Fields", "props": { "fields": [{ "label": "Error", "value": "connection reset by peer while reading the response body" }] } },
                "t": { "type": "Table", "props": { "columns": ["Host", "Status"], "rows": [["db-1", "degraded since the failover at nine"]] } },
                "c": { "type": "Checklist", "props": { "items": [{ "text": "rotate the credentials of every replica", "done": false }] } }
            }
        })))
        .unwrap();
        let lines = lines(&ui, 30, None, &no_image);
        assert!(lines.iter().all(|l| l.width() <= 30));
        let text = texts(&lines).join("\n");
        for word in ["body", "nine", "replica"] {
            assert!(text.contains(word), "{text}");
        }
        assert!(!text.contains('…'), "{text}");
    }

    #[test]
    fn another_version_is_left_to_the_text() {
        let mut block = sample(None);
        block["version"] = json!(2);
        assert!(block_of(&message(block)).is_none());
    }
}
