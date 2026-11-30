//! The Prism mark at the top of a session: the logo as a picture where the
//! terminal draws kitty graphics, and the same shapes in block glyphs elsewhere.
//!
//! The glyph form samples the logo's own polygons (`web/public/prism-logo.svg`)
//! into cells of 2×3 sextants, or 2×2 quadrants where the terminal leaves the
//! sextants to a font. Each tile is shrunk a little about its centre, so the gaps
//! between tiles survive at this size. A cell takes the logo's gradient at the
//! centre of its covered part.

use std::cell::RefCell;
use std::sync::LazyLock;

use crate::images::bitmap::Bitmap;
use crate::images::decode::decode_image;
use crate::images::graphics::{Cell, TerminalGraphics};
use crate::images::kitty::{placeholder_lines, transmit};
use crate::term::style::{Color, Style};
use crate::term::text::{Line, Span};
use crate::term::theme::spectrum_at;

/// The mark's size in cells.
pub const LOGO_COLS: usize = 14;
pub const LOGO_ROWS: usize = 6;

/// The `d` of the logo's one path, as `web/public/prism-logo.svg` has it.
const LOGO_PATH: &str = "M16.6807 12.8477L14.3613 17.001H10.1729L12.4863 12.8477L10.1729 8.70117H14.3613L16.6807 12.8477ZM19 17.001H15.2549L17.124 13.6484L19 17.001ZM3.74512 17H0L1.86914 13.6484L3.74512 17ZM6.73438 13.248H11.373L9.27246 17H4.63965L2.31934 12.8477L4.41504 9.10156L6.73438 13.248ZM13.9111 7.89941H9.27832L6.95898 12.0459L4.86426 8.2998L7.17773 4.14746H11.8164L13.9111 7.89941ZM11.373 3.3457H7.62695L9.49707 0L11.373 3.3457Z";
const VIEW_W: f64 = 19.0;
const VIEW_H: f64 = 17.001;
/// The gradient's line in the SVG's coordinates, from its first stop to its last.
const GRADIENT_FROM: (f64, f64) = (18.0, 2.0);
const GRADIENT_TO: (f64, f64) = (1.5, 17.5);
/// Each tile at this share of its size, about its centre.
const TILE_SCALE: f64 = 0.94;
/// A sub-cell is drawn when at least this share of it is covered.
const COVERAGE: f64 = 0.45;

const LOGO_PNG: &[u8] = include_bytes!("../../assets/prism-logo.png");

type Polygon = Vec<(f64, f64)>;

/// The path's closed polygons. It uses only absolute M, L, H and Z.
fn parse_path(d: &str) -> Vec<Polygon> {
    let mut polygons = Vec::new();
    let mut current: Polygon = Vec::new();
    let mut y = 0.0;
    let mut chars = d.char_indices().peekable();
    let mut command = 'M';
    let mut numbers: Vec<f64> = Vec::new();
    let flush = |command: char, numbers: &mut Vec<f64>, current: &mut Polygon, y: &mut f64| {
        match command {
            'M' | 'L' => {
                for pair in numbers.chunks(2) {
                    if let [px, py] = pair {
                        current.push((*px, *py));
                        *y = *py;
                    }
                }
            }
            'H' => {
                for px in numbers.iter() {
                    current.push((*px, *y));
                }
            }
            _ => {}
        }
        numbers.clear();
    };
    while let Some((at, ch)) = chars.next() {
        if ch.is_ascii_alphabetic() {
            flush(command, &mut numbers, &mut current, &mut y);
            command = ch;
            if ch == 'Z' && !current.is_empty() {
                polygons.push(std::mem::take(&mut current));
            }
            continue;
        }
        if ch.is_ascii_digit() || ch == '.' || ch == '-' {
            let mut end = at + ch.len_utf8();
            while let Some(&(i, c)) = chars.peek() {
                if c.is_ascii_digit() || c == '.' {
                    end = i + c.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            if let Ok(n) = d[at..end].parse() {
                numbers.push(n);
            }
        }
    }
    flush(command, &mut numbers, &mut current, &mut y);
    if !current.is_empty() {
        polygons.push(current);
    }
    polygons
}

static TILES: LazyLock<Vec<Polygon>> = LazyLock::new(|| {
    parse_path(LOGO_PATH)
        .into_iter()
        .map(|polygon| {
            let n = polygon.len() as f64;
            let cx = polygon.iter().map(|p| p.0).sum::<f64>() / n;
            let cy = polygon.iter().map(|p| p.1).sum::<f64>() / n;
            polygon
                .into_iter()
                .map(|(x, y)| (cx + (x - cx) * TILE_SCALE, cy + (y - cy) * TILE_SCALE))
                .collect()
        })
        .collect()
});

fn inside(x: f64, y: f64) -> bool {
    let mut hit = false;
    for polygon in TILES.iter() {
        let mut j = polygon.len() - 1;
        for i in 0..polygon.len() {
            let (xi, yi) = polygon[i];
            let (xj, yj) = polygon[j];
            if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                hit = !hit;
            }
            j = i;
        }
    }
    hit
}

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

/// The mark in block glyphs, `LOGO_COLS` × `LOGO_ROWS` cells for cells `aspect` times taller than wide.
pub fn glyph_lines(aspect: f64, sextants: bool) -> Vec<Line> {
    let (sub_x, sub_y) = if sextants { (2, 3) } else { (2, 2) };
    let samples = 4;
    let grid_w = LOGO_COLS as f64;
    let grid_h = LOGO_ROWS as f64 * aspect;
    let scale = (grid_w / VIEW_W).min(grid_h / VIEW_H);
    let off_x = (grid_w - VIEW_W * scale) / 2.0;
    let off_y = (grid_h - VIEW_H * scale) / 2.0;
    (0..LOGO_ROWS)
        .map(|row| {
            let mut line = Line::new();
            for col in 0..LOGO_COLS {
                let (mut bits, mut sum_x, mut sum_y, mut hits_total) = (0u32, 0.0, 0.0, 0u32);
                for j in 0..sub_y {
                    for i in 0..sub_x {
                        let mut hits = 0;
                        for a in 0..samples {
                            for b in 0..samples {
                                let gx = col as f64
                                    + (i as f64 + (a as f64 + 0.5) / samples as f64) / sub_x as f64;
                                let gy = (row as f64
                                    + (j as f64 + (b as f64 + 0.5) / samples as f64)
                                        / sub_y as f64)
                                    * aspect;
                                let (lx, ly) = ((gx - off_x) / scale, (gy - off_y) / scale);
                                if inside(lx, ly) {
                                    hits += 1;
                                    sum_x += lx;
                                    sum_y += ly;
                                }
                            }
                        }
                        hits_total += hits;
                        if hits as f64 / (samples * samples) as f64 >= COVERAGE {
                            bits |= 1 << (j * sub_x + i);
                        }
                    }
                }
                let ch = glyph(bits, sextants);
                if ch == ' ' || hits_total == 0 {
                    line.push(Span::plain(" "));
                    continue;
                }
                let n = hits_total as f64;
                let (r, g, b) = gradient_at(sum_x / n, sum_y / n);
                line.push(Span::new(
                    ch.to_string(),
                    Style::new().fg(Color::Rgb(r, g, b)),
                ));
            }
            line
        })
        .collect()
}

/// The logo as one kitty image, stored in the terminal the first time a frame shows it,
/// or in block glyphs, sampled the first time a frame shows them.
pub struct LogoImage {
    bitmap: Option<Bitmap>,
    id: u32,
    sent: bool,
    pending: RefCell<Option<String>>,
    glyphs: Option<Vec<Line>>,
}

impl LogoImage {
    pub fn new() -> LogoImage {
        LogoImage {
            bitmap: decode_image(LOGO_PNG, "image/png").ok(),
            // Placeholder colours hold 24 bits; a random id keeps two clients apart.
            id: 0x100000 + rand::random::<u32>() % 0xe00000,
            sent: false,
            pending: RefCell::new(None),
            glyphs: None,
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
    // The terminal's cell and glyphs stay the same for the session.
    image
        .glyphs
        .get_or_insert_with(|| {
            let cell = graphics.cell.unwrap_or(Cell {
                width: 10,
                height: 22,
            });
            glyph_lines(cell.height as f64 / cell.width as f64, graphics.sextants)
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_matches_the_web_logo() {
        let svg = include_str!("../../../web/public/prism-logo.svg");
        assert!(svg.contains(&format!("d=\"{LOGO_PATH}\"")));
    }

    #[test]
    fn parses_the_six_tiles() {
        let tiles = parse_path(LOGO_PATH);
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            tiles[5],
            vec![
                (11.373, 3.3457),
                (7.62695, 3.3457),
                (9.49707, 0.0),
                (11.373, 3.3457)
            ]
        );
    }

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
        let lines = glyph_lines(2.2, true);
        assert_eq!(lines.len(), LOGO_ROWS);
        assert!(lines.iter().all(|l| l.width() == LOGO_COLS));
        // The apex sits in the top row, the two bottom corners in the last.
        let top = lines[0].text();
        let bottom = lines[LOGO_ROWS - 1].text();
        assert!(top.trim().chars().count() <= 4, "{top:?}");
        assert!(
            !bottom.starts_with(' ') || !bottom.ends_with(' '),
            "{bottom:?}"
        );
    }
}
