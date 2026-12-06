//! Pie and ring charts drawn into a bitmap, for a picture this process makes itself.

use super::bitmap::Bitmap;
use crate::term::theme::Rgb;

/// Samples per pixel along each axis, which smooth the edges.
const SAMPLES: u32 = 3;

/// One part of a ring: its weight and its colour.
#[derive(Clone, Copy, Debug)]
pub struct Wedge {
    pub weight: f64,
    pub color: Rgb,
}

/// A band between two radii, each a share of the chart's radius. A band from 0 is a pie.
pub struct Ring {
    pub inner: f64,
    pub outer: f64,
    pub wedges: Vec<Wedge>,
}

/// `rings` in a `width` × `height` bitmap, each starting at twelve o'clock and
/// running clockwise, transparent elsewhere. A wedge of no weight takes no room,
/// and a ring of no weight is not drawn.
pub fn rings(rings: &[Ring], width: u32, height: u32) -> Bitmap {
    // Each ring's wedge ends, as shares of a turn.
    let ends: Vec<Option<Vec<f64>>> = rings
        .iter()
        .map(|ring| {
            let total: f64 = ring.wedges.iter().map(|w| w.weight.max(0.0)).sum();
            (total > 0.0).then(|| {
                let mut at = 0.0;
                ring.wedges
                    .iter()
                    .map(|w| {
                        at += w.weight.max(0.0) / total;
                        at
                    })
                    .collect()
            })
        })
        .collect();
    let mut data = vec![0u8; (width * height * 4) as usize];
    let (cx, cy) = (width as f64 / 2.0, height as f64 / 2.0);
    let radius = cx.min(cy) - 1.0;
    let step = 1.0 / SAMPLES as f64;
    for y in 0..height {
        for x in 0..width {
            // Colour summed over the samples inside a ring, and how many those are.
            let (mut r, mut g, mut b, mut inside) = (0.0, 0.0, 0.0, 0u32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let dx = x as f64 + (sx as f64 + 0.5) * step - cx;
                    let dy = y as f64 + (sy as f64 + 0.5) * step - cy;
                    let distance = (dx * dx + dy * dy).sqrt() / radius;
                    let Some((ring, ends)) = rings.iter().zip(&ends).find_map(|(ring, ends)| {
                        let ends = ends.as_ref()?;
                        (ring.inner <= distance && distance <= ring.outer).then_some((ring, ends))
                    }) else {
                        continue;
                    };
                    // 0 at twelve o'clock, growing clockwise to 1.
                    let turn = (dx.atan2(-dy) / std::f64::consts::TAU).rem_euclid(1.0);
                    let wedge = ends
                        .iter()
                        .position(|end| turn < *end)
                        .map_or(ring.wedges[ring.wedges.len() - 1], |i| ring.wedges[i]);
                    let (wr, wg, wb) = wedge.color;
                    r += wr as f64;
                    g += wg as f64;
                    b += wb as f64;
                    inside += 1;
                }
            }
            if inside == 0 {
                continue;
            }
            let n = inside as f64;
            let at = ((y * width + x) * 4) as usize;
            data[at] = (r / n).round() as u8;
            data[at + 1] = (g / n).round() as u8;
            data[at + 2] = (b / n).round() as u8;
            data[at + 3] = (255.0 * n / (SAMPLES * SAMPLES) as f64).round() as u8;
        }
    }
    Bitmap {
        width,
        height,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(bitmap: &Bitmap, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * bitmap.width + x) * 4) as usize;
        bitmap.data[at..at + 4].try_into().unwrap()
    }

    fn wedge(weight: f64, color: Rgb) -> Wedge {
        Wedge { weight, color }
    }

    #[test]
    fn draws_a_pie_clockwise_from_the_top() {
        let red = (255, 0, 0);
        let blue = (0, 0, 255);
        let pie = Ring {
            inner: 0.0,
            outer: 1.0,
            wedges: vec![wedge(1.0, red), wedge(3.0, blue)],
        };
        let chart = rings(&[pie], 40, 40);
        // The right half of the top quarter is the first wedge, the rest the second.
        assert_eq!(pixel(&chart, 25, 10), [255, 0, 0, 255]);
        assert_eq!(pixel(&chart, 25, 30), [0, 0, 255, 255]);
        assert_eq!(pixel(&chart, 10, 10), [0, 0, 255, 255]);
        // The corners are outside the circle.
        assert_eq!(pixel(&chart, 0, 0)[3], 0);
    }

    #[test]
    fn draws_a_ring_around_a_disc_with_a_gap_between() {
        let disc = Ring {
            inner: 0.0,
            outer: 0.5,
            wedges: vec![wedge(1.0, (255, 0, 0))],
        };
        let ring = Ring {
            inner: 0.8,
            outer: 1.0,
            wedges: vec![wedge(1.0, (0, 0, 255))],
        };
        let chart = rings(&[disc, ring], 41, 41);
        assert_eq!(pixel(&chart, 20, 20), [255, 0, 0, 255]);
        // Between the disc and the ring.
        assert_eq!(pixel(&chart, 20, 6)[3], 0);
        assert_eq!(pixel(&chart, 20, 2), [0, 0, 255, 255]);
    }

    #[test]
    fn draws_nothing_without_weight() {
        let empty = Ring {
            inner: 0.0,
            outer: 1.0,
            wedges: vec![wedge(0.0, (1, 2, 3))],
        };
        let chart = rings(&[empty], 4, 4);
        assert!(chart.data.iter().all(|byte| *byte == 0));
    }
}
