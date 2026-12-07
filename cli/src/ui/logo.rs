//! The Prism mark at the top of a session: the logo as a picture where the
//! terminal draws kitty graphics, and the same shapes in block glyphs elsewhere.
//!
//! The glyph form is a hand-drawn bitmap of sub-cells: 2×3 sextants a cell, or 2×2
//! quadrants where the terminal leaves the sextants to a font. Each gap between two
//! tiles is one sub-cell wide. A cell takes the logo's gradient at the centre of its
//! covered part.

use std::cell::RefCell;

use crate::images::bitmap::Bitmap;
use crate::images::decode::decode_image;
use crate::images::graphics::TerminalGraphics;
use crate::images::kitty::{placeholder_lines, transmit};
use crate::term::style::{Color, Style};
use crate::term::text::{Line, Span};
use crate::term::theme::spectrum_at;

/// The mark's size in cells.
pub const LOGO_COLS: usize = 14;
pub const LOGO_ROWS: usize = 6;

/// The mark's sub-cells on the sextant grid, `#` where a tile covers one.
const SEXTANT_MARK: [&str; LOGO_ROWS * 3] = [
    "............................",
    ".............##.............",
    "............####............",
    "...........######...........",
    "............................",
    "..........########..........",
    ".........##########.........",
    "........############........",
    ".......##############.......",
    ".......#######..............",
    "......#.#####...######......",
    ".....###.###.....######.....",
    "....#####.#.......######....",
    "...#######.........######...",
    "....#############.######....",
    "..##.###########.######.##..",
    ".####.#########.######.####.",
    "######.#######.######.######",
];

/// The same on the quadrant grid.
const QUADRANT_MARK: [&str; LOGO_ROWS * 2] = [
    ".............##.............",
    "............####............",
    "............................",
    "..........########..........",
    "........############........",
    ".......#######..............",
    "......#.#####...######......",
    ".....###.###.....######.....",
    "....#####.........######....",
    "....#############.######....",
    "..##.###########.######.##..",
    "#####.#########.######.#####",
];

/// The view box of `web/public/prism-logo.svg`, and its gradient's line from the
/// first stop to the last.
const VIEW_W: f64 = 19.0;
const VIEW_H: f64 = 17.0;
const GRADIENT_FROM: (f64, f64) = (18.0, 2.0);
const GRADIENT_TO: (f64, f64) = (1.5, 17.5);

const LOGO_PNG: &[u8] = include_bytes!("../../assets/prism-logo.png");

fn gradient_at(x: f64, y: f64) -> (u8, u8, u8) {
    let (vx, vy) = (
        GRADIENT_TO.0 - GRADIENT_FROM.0,
        GRADIENT_TO.1 - GRADIENT_FROM.1,
    );
    let t = ((x - GRADIENT_FROM.0) * vx + (y - GRADIENT_FROM.1) * vy) / (vx * vx + vy * vy);
    spectrum_at(t)
}

const QUADRANTS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

/// The glyph whose sub-cells are the set bits, counted left to right, then top to bottom.
fn glyph(bits: u32, sextants: bool) -> char {
    if !sextants {
        return QUADRANTS[bits as usize];
    }
    match bits {
        0 => ' ',
        63 => '█',
        21 => '▌',
        42 => '▐',
        // U+1FB00 onwards lists the other 60 patterns in order, without the two halves.
        _ => {
            let skipped = u32::from(bits > 21) + u32::from(bits > 42);
            char::from_u32(0x1FB00 + bits - 1 - skipped).unwrap_or(' ')
        }
    }
}

/// The mark in block glyphs, `LOGO_COLS` × `LOGO_ROWS` cells.
pub fn glyph_lines(sextants: bool) -> Vec<Line> {
    let mark: &[&str] = if sextants {
        &SEXTANT_MARK
    } else {
        &QUADRANT_MARK
    };
    let sub_y = mark.len() / LOGO_ROWS;
    (0..LOGO_ROWS)
        .map(|row| {
            let mut line = Line::new();
            for col in 0..LOGO_COLS {
                let (mut bits, mut sum_x, mut sum_y) = (0u32, 0.0, 0.0);
                for j in 0..sub_y {
                    for i in 0..2 {
                        let (x, y) = (col * 2 + i, row * sub_y + j);
                        if mark[y].as_bytes()[x] == b'#' {
                            bits |= 1 << (j * 2 + i);
                            sum_x += x as f64 + 0.5;
                            sum_y += y as f64 + 0.5;
                        }
                    }
                }
                if bits == 0 {
                    line.push(Span::plain(" "));
                    continue;
                }
                let covered = f64::from(bits.count_ones());
                let (r, g, b) = gradient_at(
                    sum_x / covered * VIEW_W / (LOGO_COLS * 2) as f64,
                    sum_y / covered * VIEW_H / mark.len() as f64,
                );
                line.push(Span::new(
                    glyph(bits, sextants).to_string(),
                    Style::new().fg(Color::Rgb(r, g, b)),
                ));
            }
            line
        })
        .collect()
}

/// The logo as one kitty image, stored in the terminal the first time a frame shows it.
pub struct LogoImage {
    bitmap: Option<Bitmap>,
    id: u32,
    sent: bool,
    pending: RefCell<Option<String>>,
}

impl LogoImage {
    pub fn new() -> LogoImage {
        LogoImage {
            bitmap: decode_image(LOGO_PNG, "image/png").ok(),
            // Placeholder colours hold 24 bits; a random id keeps two clients apart.
            id: 0x100000 + rand::random::<u32>() % 0xe00000,
            sent: false,
            pending: RefCell::new(None),
        }
    }

    /// The placeholder lines, queueing the picture for the terminal the first time.
    pub fn lines(&mut self) -> Option<Vec<Line>> {
        let bitmap = self.bitmap.as_ref()?;
        if !self.sent {
            self.sent = true;
            *self.pending.borrow_mut() = Some(transmit(
                bitmap,
                self.id,
                LOGO_COLS as u32,
                LOGO_ROWS as u32,
            ));
        }
        Some(placeholder_lines(
            self.id,
            LOGO_COLS as u32,
            LOGO_ROWS as u32,
        ))
    }

    /// The bytes that store the picture, once, before the frame that first shows it.
    pub fn take_transmission(&self) -> String {
        self.pending.borrow_mut().take().unwrap_or_default()
    }
}

/// The mark as this terminal draws it.
pub fn logo_lines(graphics: &TerminalGraphics, image: &mut LogoImage) -> Vec<Line> {
    if graphics.kitty
        && let Some(lines) = image.lines()
    {
        return lines;
    }
    glyph_lines(graphics.sextants)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_each_sextant_pattern_once() {
        let glyphs: std::collections::HashSet<char> = (0..64).map(|b| glyph(b, true)).collect();
        assert_eq!(glyphs.len(), 64);
        assert_eq!(glyph(1, true), '\u{1FB00}');
        assert_eq!(glyph(62, true), '\u{1FB3B}');
        assert_eq!(glyph(15, false), '█');
    }

    #[test]
    fn draws_the_mark_in_its_cells() {
        for sextants in [true, false] {
            let lines = glyph_lines(sextants);
            assert_eq!(lines.len(), LOGO_ROWS);
            assert!(lines.iter().all(|l| l.width() == LOGO_COLS));
            // The apex sits in the top row, the two bottom corners in the last.
            let top = lines[0].text();
            let bottom = lines[LOGO_ROWS - 1].text();
            assert!(top.trim().chars().count() <= 4, "{top:?}");
            assert!(
                !bottom.starts_with(' ') && !bottom.ends_with(' '),
                "{bottom:?}"
            );
        }
    }

    /// The number of 4-connected regions of `#` in a bitmap.
    fn regions(mark: &[&str]) -> usize {
        let rows: Vec<&[u8]> = mark.iter().map(|r| r.as_bytes()).collect();
        let mut seen = vec![vec![false; rows[0].len()]; rows.len()];
        let mut count = 0;
        for y in 0..rows.len() {
            for x in 0..rows[y].len() {
                if rows[y][x] != b'#' || seen[y][x] {
                    continue;
                }
                count += 1;
                seen[y][x] = true;
                let mut stack = vec![(x, y)];
                while let Some((x, y)) = stack.pop() {
                    let mut next = vec![(x + 1, y), (x, y + 1)];
                    if x > 0 {
                        next.push((x - 1, y));
                    }
                    if y > 0 {
                        next.push((x, y - 1));
                    }
                    for (nx, ny) in next {
                        if ny < rows.len()
                            && nx < rows[ny].len()
                            && rows[ny][nx] == b'#'
                            && !seen[ny][nx]
                        {
                            seen[ny][nx] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
        }
        count
    }

    #[test]
    fn keeps_the_six_tiles_apart_on_both_grids() {
        assert_eq!(regions(&SEXTANT_MARK), 6);
        assert_eq!(regions(&QUADRANT_MARK), 6);
    }
}
