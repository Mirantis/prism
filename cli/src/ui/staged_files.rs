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

pub struct StagedFiles<'a> {
    pub staged: &'a [AttachmentMeta],
    /// How many more files are uploading.
    pub uploading: usize,
    /// A submitted message waits for the uploads.
    pub send_waits: bool,
}

pub fn staged_files(
    files: StagedFiles<'_>,
    graphics: TerminalGraphics,
    images: &ImageStore,
    columns: usize,
) -> Vec<Line> {
    let width = columns.saturating_sub(1);
    let mut out = Vec::new();
    if graphics.kitty {
        out = thumbnails(files.staged, graphics, images, width);
    }
    let mut line = Line::from_spans(vec![Span::plain(" ")]);
    for a in files.staged {
        line.push(Span::new(
            format!(" 📎 {} ({}) ", a.filename, format_file_size(a.size_bytes)),
            theme::info(),
        ));
    }
    if files.uploading > 0 {
        let then = if files.send_waits {
            ", then your message sends"
        } else {
            ""
        };
        line.push(Span::new(
            format!(" Uploading {} file(s){then} ", files.uploading),
            theme::info(),
        ));
    }
    line.push(Span::new("  /detach to remove", theme::dim()));
    out.extend(wrap_lines(&[line], width));
    out
}

/// One band of thumbnails, left to right with a column before each, as many as fit
/// `width`. An image still loading, or of a type with no decoder, has none.
fn thumbnails(
    staged: &[AttachmentMeta],
    graphics: TerminalGraphics,
    images: &ImageStore,
    width: usize,
) -> Vec<Line> {
    let cell = graphics.cell.unwrap_or(DEFAULT_CELL);
    let max_cols = THUMBNAIL_COLUMNS.min(width.saturating_sub(1).max(1) as u32);
    let mut band: Vec<Line> = Vec::new();
    let mut used = 0;
    for a in staged {
        let Some(thumbnail) = images.placeholder(a, cell, max_cols, THUMBNAIL_ROWS) else {
            continue;
        };
        let end = used + 1 + thumbnail.first().map_or(0, Line::width);
        if end > width {
            break;
        }
        if band.len() < thumbnail.len() {
            band.resize(thumbnail.len(), Line::new());
        }
        for (line, part) in band.iter_mut().zip(thumbnail) {
            line.pad_to(used + 1);
            line.append(part);
        }
        used = end;
    }
    band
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

    fn staged(staged: &[AttachmentMeta]) -> StagedFiles<'_> {
        StagedFiles {
            staged,
            uploading: 0,
            send_waits: false,
        }
    }

    fn placeholders(line: &Line) -> usize {
        line.text().matches('\u{10EEEE}').count()
    }

    #[test]
    fn a_kitty_terminal_shows_each_image_as_a_thumbnail_above_the_row() {
        let images = loaded(&["one", "two"]);
        let lines = staged_files(staged(&[png("one"), png("two")]), KITTY, &images, 80);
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
    fn images_past_the_width_show_in_the_row_only() {
        let images = loaded(&["one", "two"]);
        let files = [png("one"), png("two")];
        let lines = staged_files(staged(&files), KITTY, &images, 24);
        let drawn = lines.iter().filter(|l| placeholders(l) > 0).count();
        assert_eq!(drawn, THUMBNAIL_ROWS as usize);
        assert_eq!(placeholders(&lines[0]), 16);
        let row: String = lines[drawn..].iter().map(Line::text).collect();
        assert!(row.contains("one.png") && row.contains("two.png"), "{row}");
    }

    #[test]
    fn the_row_names_the_uploads_and_the_message_that_waits_for_them() {
        let row = |send_waits| {
            let files = StagedFiles {
                staged: &[],
                uploading: 2,
                send_waits,
            };
            staged_files(files, TerminalGraphics::TEXT, &ImageStore::new(), 80)[0].text()
        };
        assert_eq!(row(false), "  Uploading 2 file(s)   /detach to remove");
        assert_eq!(
            row(true),
            "  Uploading 2 file(s), then your message sends   /detach to remove"
        );
    }

    #[test]
    fn a_terminal_without_kitty_graphics_and_an_image_still_loading_show_the_row() {
        let images = loaded(&["one"]);
        let plain = staged_files(staged(&[png("one")]), TerminalGraphics::TEXT, &images, 80);
        assert_eq!(plain.len(), 1);
        let loading = staged_files(staged(&[png("other")]), KITTY, &ImageStore::new(), 80);
        assert_eq!(loading.len(), 1);
        assert!(loading[0].text().contains("📎 other.png"));
    }
}
