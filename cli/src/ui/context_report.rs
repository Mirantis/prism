//! The `/context` report: what fills the conversation's context. On a terminal
//! that draws pictures, a pie of what is in use ringed by the window, beside its
//! legend; else a grid of cells, each one percent of the window.

use super::message_list::{DEFAULT_CELL, Screen};
use crate::api::ContextBreakdown;
use crate::images::bitmap::MAX_IMAGE_ROWS;
use crate::images::pie::{Ring, Wedge, rings};
use crate::protocol::TuiMessage;
use crate::term::style::{Color, Style};
use crate::term::text::{Line, Span};
use crate::term::theme::{self, hex, revision, rgb, theme};

/// The `triggeredBy` of the report's system line. The line's `blocks` hold the breakdown.
pub const CONTEXT_REPORT: &str = "CONTEXT_REPORT";

/// The columns between the picture and the legend.
const GAP: usize = 3;
/// The narrowest legend shown beside the picture rather than under it.
const LEGEND_WIDTH: usize = 34;
const GRID_SIDE: usize = 10;

/// The categories' colours in a fixed order, on a dark and on a light background: a
/// categorical palette whose neighbours stay apart for colour-blind readers.
const DARK_CATEGORIES: [u32; 7] = [
    0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef,
];
const LIGHT_CATEGORIES: [u32; 7] = [
    0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2,
];

/// One part of the picture: a category or the free space.
struct Slice {
    label: String,
    tokens: i64,
    color: Color,
    /// The grid's cell for this part.
    glyph: &'static str,
    category: bool,
}

/// The report as plain text, which `/copy` copies.
pub fn report_text(b: &ContextBreakdown) -> String {
    let mut lines = vec![format!("Context usage · {}", b.model_id), usage(b)];
    for slice in slices(b) {
        lines.push(format!(
            "{}: {}",
            slice.label,
            share(slice.tokens, whole(b))
        ));
    }
    lines.extend(footer(b));
    lines.join("\n")
}

/// The report's rows, or `None` when the line holds no breakdown.
pub fn report_lines(message: &TuiMessage, screen: &Screen<'_>, width: usize) -> Option<Vec<Line>> {
    let b: ContextBreakdown = serde_json::from_value(message.blocks.clone()).ok()?;
    let slices = slices(&b);
    let legend = legend(&b, &slices, screen.graphics.kitty);
    let picture = if screen.graphics.kitty {
        let cell = screen.graphics.cell.unwrap_or(DEFAULT_CELL);
        let rows = (legend.len() as u32).min(MAX_IMAGE_ROWS);
        // Square on screen: as many pixels across as down.
        let cols = ((rows * cell.height) as f64 / cell.width as f64).round() as u32;
        let key = format!("{}:{}", message.id, revision());
        let chart = chart(&slices, b.window_tokens.is_some());
        screen
            .images
            .drawn(&key, cell, cols, rows, |w, h| rings(&chart, w, h))
    } else {
        b.window_tokens
            .map(|window| grid(&slices, window))
            .unwrap_or_default()
    };
    Some(side_by_side(picture, legend, width))
}

/// A disc of what is in use, by category. When the window is known, a ring around
/// it shows how full the window is: each category, then the free space.
fn chart(slices: &[Slice], window_known: bool) -> Vec<Ring> {
    let wedge = |s: &Slice| Wedge {
        weight: s.tokens as f64,
        color: s.color.to_rgb(),
    };
    let disc: Vec<Wedge> = slices.iter().filter(|s| s.category).map(wedge).collect();
    if !window_known {
        return vec![Ring {
            inner: 0.0,
            outer: 1.0,
            wedges: disc,
        }];
    }
    vec![
        Ring {
            inner: 0.0,
            outer: 0.74,
            wedges: disc,
        },
        Ring {
            inner: 0.84,
            outer: 1.0,
            wedges: slices.iter().map(wedge).collect(),
        },
    ]
}

/// The legend beside the picture, or under it when the two do not fit side by side.
fn side_by_side(picture: Vec<Line>, legend: Vec<Line>, width: usize) -> Vec<Line> {
    let picture_width = picture.iter().map(Line::width).max().unwrap_or(0);
    if picture.is_empty() || picture_width + GAP + LEGEND_WIDTH > width {
        let mut out = picture;
        out.extend(legend);
        return out;
    }
    let rows = picture.len().max(legend.len());
    let mut legend = legend.into_iter();
    let mut picture = picture.into_iter();
    (0..rows)
        .map(|_| {
            let mut line = picture.next().unwrap_or_default();
            line.pad_to(picture_width + GAP);
            if let Some(text) = legend.next() {
                line.append(text);
            }
            line
        })
        .collect()
}

fn slices(b: &ContextBreakdown) -> Vec<Slice> {
    let t = theme();
    let palette = if t.light {
        LIGHT_CATEGORIES
    } else {
        DARK_CATEGORIES
    };
    let mut out: Vec<Slice> = b
        .categories
        .iter()
        .enumerate()
        .map(|(i, c)| Slice {
            label: c.label.clone(),
            tokens: c.tokens,
            color: rgb(hex(palette[i % palette.len()])),
            glyph: "⛁",
            category: true,
        })
        .collect();
    if let Some(free) = b.free_tokens {
        out.push(Slice {
            label: "Free space".into(),
            tokens: free,
            color: t.faint,
            glyph: "⛶",
            category: false,
        });
    }
    out
}

/// What the shares are of: the window, or the total in use when the window is unknown.
fn whole(b: &ContextBreakdown) -> i64 {
    b.window_tokens.unwrap_or(b.used_tokens).max(1)
}

fn usage(b: &ContextBreakdown) -> String {
    let about = if b.measured { "" } else { "about " };
    match b.window_tokens {
        Some(window) => format!(
            "{about}{}/{} tokens ({})",
            tokens(b.used_tokens),
            tokens(window),
            percent(b.used_tokens, window)
        ),
        None => format!("{about}{} tokens", tokens(b.used_tokens)),
    }
}

fn footer(b: &ContextBreakdown) -> Vec<String> {
    let compaction = match b.compaction_threshold_percent {
        Some(threshold) => format!("Auto-compaction at {threshold}% of the window"),
        None => "Auto-compaction is off".into(),
    };
    let deferred = if b.deferred_tools > 0 {
        format!(" ({} loaded on demand)", b.deferred_tools)
    } else {
        String::new()
    };
    let count = |n: usize, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
    vec![
        compaction,
        format!(
            "{}{deferred} · {}",
            count(b.mcp_tools, "MCP tool"),
            count(b.skills, "skill")
        ),
    ]
}

fn legend(b: &ContextBreakdown, slices: &[Slice], pie: bool) -> Vec<Line> {
    let mut out = vec![
        Line::styled("Context usage", Style::new().bold()),
        Line::plain(usage(b)),
        Line::new(),
    ];
    for slice in slices {
        // Beside the picture, the mark takes the colour the picture draws in.
        let (mark, color) = if pie {
            ("●", rgb(slice.color.to_rgb()))
        } else {
            (slice.glyph, slice.color)
        };
        out.push(Line::from_spans(vec![
            Span::new(format!("{mark} "), Style::new().fg(color)),
            Span::plain(format!("{}: ", slice.label)),
            Span::new(share(slice.tokens, whole(b)), theme::dim()),
        ]));
    }
    out.push(Line::new());
    out.extend(footer(b).into_iter().map(|l| Line::styled(l, theme::dim())));
    out
}

/// A 10 × 10 grid, each cell one percent of the window, filled in slice order.
fn grid(slices: &[Slice], window: i64) -> Vec<Line> {
    let cells = GRID_SIDE * GRID_SIDE;
    let counts = apportion(
        &slices.iter().map(|s| s.tokens.max(0)).collect::<Vec<_>>(),
        window.max(1),
        cells,
    );
    let mut glyphs: Vec<&Slice> = Vec::with_capacity(cells);
    for (slice, count) in slices.iter().zip(counts) {
        glyphs.extend(std::iter::repeat_n(slice, count));
    }
    glyphs
        .chunks(GRID_SIDE)
        .map(|row| {
            Line::from_spans(
                row.iter()
                    .map(|s| Span::new(format!("{} ", s.glyph), Style::new().fg(s.color)))
                    .collect(),
            )
        })
        .collect()
}

/// `cells` shared out in proportion to `parts` of `whole`, by the largest remainder,
/// so the counts add up to `cells` when the parts fill the whole.
fn apportion(parts: &[i64], whole: i64, cells: usize) -> Vec<usize> {
    let exact: Vec<f64> = parts
        .iter()
        .map(|p| *p as f64 * cells as f64 / whole as f64)
        .collect();
    let mut counts: Vec<usize> = exact.iter().map(|e| e.floor() as usize).collect();
    let target = (exact.iter().sum::<f64>().round() as usize).min(cells);
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|a, b| {
        (exact[*b] - exact[*b].floor()).total_cmp(&(exact[*a] - exact[*a].floor()))
    });
    let mut given: usize = counts.iter().sum();
    for i in order {
        if given >= target {
            break;
        }
        counts[i] += 1;
        given += 1;
    }
    counts
}

/// `2.9k (0.7%)`.
fn share(part: i64, whole: i64) -> String {
    format!("{} ({})", tokens(part), percent(part, whole))
}

/// `950`, `2.9k`, `196.4k`, `1.2M`.
fn tokens(n: i64) -> String {
    let short = |value: f64, unit: &str| {
        let text = format!("{value:.1}");
        format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
    };
    match n {
        n if n < 1_000 => n.to_string(),
        n if n < 1_000_000 => short(n as f64 / 1_000.0, "k"),
        n => short(n as f64 / 1_000_000.0, "M"),
    }
}

/// `0.7%` under one percent, whole percents above.
fn percent(part: i64, whole: i64) -> String {
    let p = 100.0 * part as f64 / whole.max(1) as f64;
    if p > 0.0 && p < 0.05 {
        "<0.1%".into()
    } else if p > 0.0 && p < 1.0 {
        format!("{p:.1}%")
    } else {
        format!("{}%", p.round())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::thread_reports::ContextCategory;

    fn breakdown() -> ContextBreakdown {
        ContextBreakdown {
            model_id: "example-model".into(),
            window_tokens: Some(400_000),
            used_tokens: 196_400,
            measured: true,
            categories: vec![
                ContextCategory {
                    id: "systemPrompt".into(),
                    label: "System prompt".into(),
                    tokens: 2_900,
                },
                ContextCategory {
                    id: "messages".into(),
                    label: "Messages".into(),
                    tokens: 193_500,
                },
            ],
            free_tokens: Some(203_600),
            compaction_threshold_percent: Some(90),
            mcp_tools: 260,
            deferred_tools: 260,
            skills: 61,
        }
    }

    #[test]
    fn formats_tokens_and_shares() {
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(2_900), "2.9k");
        assert_eq!(tokens(400_000), "400k");
        assert_eq!(tokens(1_250_000), "1.2M");
        assert_eq!(share(2_900, 400_000), "2.9k (0.7%)");
        assert_eq!(percent(196_400, 400_000), "49%");
        assert_eq!(percent(380, 1_000_000), "<0.1%");
        assert_eq!(percent(0, 1_000_000), "0%");
    }

    #[test]
    fn writes_the_report_as_text() {
        assert_eq!(
            report_text(&breakdown()),
            "Context usage · example-model\n\
196.4k/400k tokens (49%)\n\
System prompt: 2.9k (0.7%)\n\
Messages: 193.5k (48%)\n\
Free space: 203.6k (51%)\n\
Auto-compaction at 90% of the window\n\
260 MCP tools (260 loaded on demand) · 61 skills"
        );
    }

    #[test]
    fn fills_the_grid_in_slice_order() {
        let b = breakdown();
        let lines = grid(&slices(&b), 400_000);
        assert_eq!(lines.len(), GRID_SIDE);
        let text: String = lines.iter().map(Line::text).collect();
        assert_eq!(text.matches('⛁').count(), 49);
        assert_eq!(text.matches('⛶').count(), 51);
        assert!(lines[0].text().starts_with("⛁ "));
        assert!(lines[9].text().ends_with("⛶ "));
    }

    #[test]
    fn rings_what_is_in_use_with_the_window() {
        let b = breakdown();
        let known = chart(&slices(&b), true);
        let weights = |ring: &Ring| ring.wedges.iter().map(|w| w.weight).collect::<Vec<_>>();
        assert_eq!(weights(&known[0]), vec![2_900.0, 193_500.0]);
        assert_eq!(weights(&known[1]), vec![2_900.0, 193_500.0, 203_600.0]);

        let unknown = ContextBreakdown {
            window_tokens: None,
            free_tokens: None,
            ..b
        };
        let disc_only = chart(&slices(&unknown), false);
        assert_eq!(disc_only.len(), 1);
        assert_eq!(disc_only[0].outer, 1.0);
    }

    #[test]
    fn shares_cells_by_the_largest_remainder() {
        assert_eq!(apportion(&[1, 1, 1], 3, 10), vec![4, 3, 3]);
        assert_eq!(apportion(&[25, 0], 100, 100), vec![25, 0]);
    }
}
