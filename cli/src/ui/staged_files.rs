//! The files staged for the next message, above the composer: a thumbnail of
//! each image where the terminal draws kitty graphics, then one row naming every
//! file with its size.

use crate::attachments::format_file_size;
use crate::images::graphics::TerminalGraphics;
use crate::protocol::AttachmentMeta;
use crate::term::text::{Line, Span, wrap_lines};
use crate::term::theme;
use crate::ui::message_list::DEFAULT_CELL;
use crate::ui::render_cache::ImageStore;

/// The largest thumbnail, in cells.
const THUMBNAIL_COLUMNS: u32 = 20;
const THUMBNAIL_ROWS: u32 = 4;

pub fn staged_files(
    staged: &[AttachmentMeta],
    graphics: TerminalGraphics,
    images: &ImageStore,
    columns: usize,
) -> Vec<Line> {
    let width = columns.saturating_sub(1);
    let mut out = Vec::new();
    if graphics.kitty {
        let cell = graphics.cell.unwrap_or(DEFAULT_CELL);
        let max_cols = THUMBNAIL_COLUMNS.min(width.saturating_sub(1).max(1) as u32);
        // An image still loading, or of a type with no decoder, has no thumbnail yet.
        let thumbnails: Vec<Vec<Line>> = staged
            .iter()
            .filter_map(|a| images.placeholder(a, cell, max_cols, THUMBNAIL_ROWS))
            .collect();
        out.extend(side_by_side(thumbnails, width));
    }
    let mut line = Line::from_spans(vec![Span::plain(" ")]);
    for a in staged {
        line.push(Span::new(
            format!(" 📎 {} ({}) ", a.filename, format_file_size(a.size_bytes)),
            theme::info(),
        ));
    }
    line.push(Span::new("  /detach to remove", theme::dim()));
    out.extend(wrap_lines(&[line], width));
    out
}

/// The thumbnails left to right after a one-column indent, one column apart, in as
/// many bands as `width` needs.
fn side_by_side(thumbnails: Vec<Vec<Line>>, width: usize) -> Vec<Line> {
    let mut bands: Vec<Vec<Vec<Line>>> = Vec::new();
    let mut used = 0;
    for thumbnail in thumbnails {
        let w = thumbnail.first().map_or(0, Line::width);
        if bands.is_empty() || used + 1 + w > width {
            bands.push(Vec::new());
            used = 0;
        }
        used += 1 + w;
        bands.last_mut().unwrap().push(thumbnail);
    }
    let mut out = Vec::new();
    for band in bands {
        let height = band.iter().map(Vec::len).max().unwrap_or(0);
        for row in 0..height {
            let mut line = Line::new();
            for thumbnail in &band {
                line.push(Span::plain(" "));
                let w = thumbnail.first().map_or(0, Line::width);
                let mut part = thumbnail.get(row).cloned().unwrap_or_default();
                part.pad_to(w);
                line.append(part);
            }
            out.push(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::images::bitmap::Bitmap;
    use crate::images::graphics::Cell;

    fn png(id: &str) -> AttachmentMeta {
        AttachmentMeta {
            id: id.into(),
            filename: format!("{id}.png"),
            media_type: "image/png".into(),
            size_bytes: 2048.0,
            category: "image".into(),
            expired: false,
            inline: false,
        }
    }

    const KITTY: TerminalGraphics = TerminalGraphics {
        kitty: true,
        cell: Some(Cell {
            width: 10,
            height: 20,
        }),
        background: None,
        sextants: false,
    };

    /// A store holding a 400 × 200 picture for each id.
    fn loaded(ids: &[&str]) -> ImageStore {
        let images = ImageStore::new();
        for id in ids {
            let bitmap = Bitmap {
                width: 400,
                height: 200,
                data: vec![255; 400 * 200 * 4],
            };
            images.loaded(id.to_string(), Some(Arc::new(bitmap)));
        }
        images
    }

    fn placeholders(line: &Line) -> usize {
        line.text().matches('\u{10EEEE}').count()
    }

    #[test]
    fn a_kitty_terminal_shows_each_image_as_a_thumbnail_above_the_row() {
        let images = loaded(&["one", "two"]);
        let lines = staged_files(&[png("one"), png("two")], KITTY, &images, 80);
        // 400 × 200 pixels in 10 × 20 cells is 40 × 10 cells, made 16 × 4 to fit four rows.
        assert_eq!(lines.len(), 5);
        assert_eq!(placeholders(&lines[0]), 32);
        assert_eq!(placeholders(&lines[3]), 32);
        assert!(images.take_transmissions().contains("\x1b_Ga=T,U=1"));
        assert_eq!(
            lines[4].text(),
            "  📎 one.png (2.0 KB)  📎 two.png (2.0 KB)   /detach to remove"
        );
    }

    #[test]
    fn thumbnails_that_do_not_fit_beside_each_other_take_a_band_each() {
        let images = loaded(&["one", "two"]);
        let lines = staged_files(&[png("one"), png("two")], KITTY, &images, 16);
        assert_eq!(placeholders(&lines[0]), 14);
        assert_eq!(placeholders(&lines[4]), 14);
        assert_eq!(placeholders(&lines[8]), 0);
    }

    #[test]
    fn a_terminal_without_kitty_graphics_and_an_image_still_loading_show_the_row() {
        let images = loaded(&["one"]);
        let plain = staged_files(&[png("one")], TerminalGraphics::TEXT, &images, 80);
        assert_eq!(plain.len(), 1);
        let loading = staged_files(&[png("other")], KITTY, &ImageStore::new(), 80);
        assert_eq!(loading.len(), 1);
        assert!(loading[0].text().contains("📎 other.png"));
    }
}
