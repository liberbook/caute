//! Filling outlines: exact area coverage, by accumulation.
//!
//! Every edge adds to the pixels it passes how much the covered area to its
//! right changes there, signed by its direction. A running sum along a row
//! then gives each pixel's coverage, holes included, without sorting edges
//! or looking at a pixel twice.

use crate::limits::MASK_SIDE;
use crate::outline::{Command, Outline, Point};

/// An 8-bit coverage mask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    /// Offset of the left edge from the pen.
    pub left: i32,
    /// Offset of the top edge from the baseline (negative = above).
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// `width * height` values, row by row.
    pub coverage: Box<[u8]>,
}

/// Memory kept between glyphs, in cells; a glyph of 128 pixels fits.
const KEPT_CELLS: usize = 32 * 1024;
/// Beside its pixels a row has room for what lies right of them.
const MARGIN: usize = 2;

/// Fills outlines. Made to be reused: it keeps its working memory.
#[derive(Debug, Default)]
pub struct Rasterizer {
    /// Changes of coverage, `stride` per row.
    cells: Vec<f32>,
    stride: usize,
    /// Width of the mask: no edge goes beyond it.
    right: f32,
}

impl Rasterizer {
    /// Fill `outline` so that `units_per_em` of its units are `size` pixels,
    /// with the pen `offset` pixels right of a pixel's edge. `None` if it
    /// covers nothing or is larger than anything that is drawn.
    pub fn fill(&mut self, outline: &Outline, size: f32, units_per_em: u16, offset: f32) -> Option<Mask> {
        let bounds = outline.bounds()?;
        let em = f32::from(units_per_em);
        // Multiplied first: a glyph that is 63 pixels high should not get a
        // 64th, empty one because the scale has no exact binary value.
        let pixels = |units: f32| units * size / em;
        let (left, right) = ((pixels(bounds.min.x) + offset).floor(), (pixels(bounds.max.x) + offset).ceil());
        let (top, bottom) = (-pixels(bounds.max.y).ceil(), -pixels(bounds.min.y).floor());
        let (width, height) = (right - left, bottom - top);
        // Written so that it is false for NaN.
        let fits = |side: f32| (1.0..=MASK_SIDE).contains(&side);
        if !(fits(width) && fits(height)) {
            return None;
        }
        self.right = width;
        self.stride = (width as usize).checked_add(MARGIN)?;
        self.cells.clear();
        self.cells.resize(self.stride.checked_mul(height as usize)?, 0.0);

        let scale = size / em;
        let place = |point: Point| Point::new(point.x * scale + (offset - left), point.y * -scale - top);
        let mut at = Point::default();
        for command in outline.commands() {
            at = match *command {
                Command::Move(to) => place(to),
                Command::Line(to) => self.line(at, place(to)),
                Command::Quad(control, to) => self.quad(at, place(control), place(to)),
                Command::Cubic(control1, control2, to) => self.cubic(at, place(control1), place(control2), place(to), 0),
            };
        }

        let mask = Mask {
            left: left as i32,
            top: top as i32,
            width: width as u32,
            height: height as u32,
            coverage: self.coverage((width as usize).checked_mul(height as usize)?),
        };
        // One very large glyph should not cost memory for good.
        if self.cells.capacity() > KEPT_CELLS {
            self.cells = Vec::new();
        }
        Some(mask)
    }

    fn coverage(&self, size: usize) -> Box<[u8]> {
        let mut coverage = Vec::with_capacity(size);
        for row in self.cells.chunks_exact(self.stride.max(1)) {
            let mut sum = 0.0f32;
            coverage.extend(row.iter().take(row.len().saturating_sub(MARGIN)).map(|change| {
                sum += change;
                // Overlapping contours add up to more than 1.
                (sum.abs().min(1.0) * 255.0 + 0.5) as u8
            }));
        }
        coverage.into_boxed_slice()
    }

    /// Add an edge; returns its end, as the curves do.
    #[inline]
    fn line(&mut self, from: Point, to: Point) -> Point {
        let (direction, high, low) = if from.y < to.y { (1.0, from, to) } else { (-1.0, to, from) };
        let height = low.y - high.y;
        if height <= f32::EPSILON {
            return to;
        }
        let slope = (low.x - high.x) / height;
        // Casts to integers round towards zero and stop at zero.
        let first = high.y as usize;
        let mut x = high.x;
        let mut y = high.y;
        let rows = self.cells.get_mut(first.saturating_mul(self.stride)..).unwrap_or(&mut []);
        for (row, bottom) in rows.chunks_exact_mut(self.stride.max(1)).zip(first..) {
            if y >= low.y {
                break;
            }
            let next_y = (bottom as f32 + 1.0).min(low.y);
            let share = next_y - y;
            let next_x = x + slope * share;
            let (start, end) = if x < next_x { (x, next_x) } else { (next_x, x) };
            // Rounding may lead a hair outside.
            cross(row, start.clamp(0.0, self.right), end.clamp(0.0, self.right), share * direction);
            (x, y) = (next_x, next_y);
        }
        to
    }

    /// The number of lines grows with the square root of the bend, which
    /// keeps the largest distance from the curve about the same (a seventh
    /// of a pixel).
    fn quad(&mut self, from: Point, control: Point, to: Point) -> Point {
        let bend = (from.x - 2.0 * control.x + to.x, from.y - 2.0 * control.y + to.y);
        let bend = bend.0 * bend.0 + bend.1 * bend.1;
        if bend < 1.0 / 3.0 {
            return self.line(from, to);
        }
        // At most some 150 for the largest mask.
        let lines = (1.0 + (3.0 * bend).sqrt().sqrt()) as u16;
        let step = 1.0 / f32::from(lines);
        let mut at = from;
        for index in 1..lines {
            let t = f32::from(index) * step;
            at = self.line(at, between(between(from, control, t), between(control, to, t), t));
        }
        self.line(at, to)
    }

    /// Halved until each part is about as long as the straight way.
    fn cubic(&mut self, from: Point, control1: Point, control2: Point, to: Point, depth: u8) -> Point {
        const MAX_DEPTH: u8 = 12;
        let way = distance(from, control1) + distance(control1, control2) + distance(control2, to);
        let straight = distance(from, to);
        if depth >= MAX_DEPTH || way * way - straight * straight <= 0.35 * 0.35 {
            return self.line(from, to);
        }
        let (a, b, c) = (from.middle(control1), control1.middle(control2), control2.middle(to));
        let (ab, bc) = (a.middle(b), b.middle(c));
        let half = ab.middle(bc);
        let depth = depth.saturating_add(1);
        self.cubic(from, a, ab, half, depth);
        self.cubic(half, bc, c, to, depth)
    }
}

fn between(from: Point, to: Point, t: f32) -> Point {
    Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
}

fn distance(from: Point, to: Point) -> f32 {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    (dx * dx + dy * dy).sqrt()
}

/// Add the part of an edge inside one row. It goes from `start` to `end`
/// (left to right) and has the signed height `share`. Right of the edge a
/// pixel gains all of `share`; a pixel it crosses gains the area right of
/// the edge. Cells store differences between neighbours.
#[inline]
fn cross(row: &mut [f32], start: f32, end: f32, share: f32) {
    let first = start as usize;
    let into = start - first as f32;
    // The usual case: within one pixel.
    if end <= first as f32 + 1.0 {
        let left_part = (into + (end - first as f32)) * 0.5;
        if let Some([cell, next]) = row.get_mut(first..).and_then(|row| row.first_chunk_mut()) {
            *cell += share * (1.0 - left_part);
            *next += share * left_part;
        }
        return;
    }
    // Height the edge gains per pixel, as a part of `share`.
    let rate = 1.0 / (end - start);
    let mut covered = 0.0;
    let mut pixel = first as f32;
    for cell in row.get_mut(first..).unwrap_or(&mut []) {
        let area = if pixel <= start {
            let gone = 1.0 - into;
            0.5 * rate * gone * gone
        } else if pixel + 1.0 < end {
            rate * (pixel + 0.5 - start)
        } else if pixel < end {
            let left = end - pixel;
            1.0 - 0.5 * rate * left * left
        } else {
            1.0
        };
        *cell += share * (area - covered);
        if pixel >= end {
            return;
        }
        covered = area;
        pixel += 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::OutlineSink;

    fn polygon(contours: &[&[(f32, f32)]]) -> Outline {
        let mut outline = Outline::default();
        for contour in contours {
            for (index, &(x, y)) in contour.iter().enumerate() {
                if index == 0 { outline.move_to(Point::new(x, y)) } else { outline.line_to(Point::new(x, y)) }
            }
            outline.close();
        }
        outline
    }

    fn fill(outline: &Outline, scale: f32, offset: f32) -> Mask {
        Rasterizer::default().fill(outline, scale * 100.0, 100, offset).expect("a mask")
    }

    #[test]
    fn coverage_is_the_area() {
        // From (1.5, 0.25) to (4, 2): parts of pixels on two sides.
        let mask = fill(&polygon(&[&[(1.5, 0.25), (4.0, 0.25), (4.0, 2.0), (1.5, 2.0)]]), 1.0, 0.0);
        assert_eq!((mask.left, mask.top, mask.width, mask.height), (1, -2, 3, 2));
        assert_eq!(*mask.coverage, [128, 255, 255, 96, 191, 191]);
        // The other way round, moved by the sub-pixel offset, scaled.
        let mask = fill(&polygon(&[&[(3.0, 0.5), (3.0, 4.0), (8.0, 4.0), (8.0, 0.5)]]), 0.5, 0.5);
        assert_eq!((mask.left, mask.width), (2, 3));
        assert_eq!(*mask.coverage, [255, 255, 128, 191, 191, 96]);
    }

    #[test]
    fn slopes_holes_and_overlaps() {
        // Half of a square, cut along the diagonal.
        let mask = fill(&polygon(&[&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)]]), 1.0, 0.0);
        assert_eq!(mask.coverage[..4], [0, 0, 0, 128]);
        assert_eq!(mask.coverage[12..], [128, 255, 255, 255]);
        // An edge that crosses several pixels of one row.
        let mask = fill(&polygon(&[&[(0.0, 0.0), (4.0, 0.0), (4.0, 1.0)]]), 1.0, 0.0);
        assert_eq!(*mask.coverage, [32, 96, 159, 223]);
        let square = |from: f32, to: f32| [(from, from), (to, from), (to, to), (from, to)];
        let reversed = |mut points: [(f32, f32); 4]| {
            points.reverse();
            points
        };
        let hole = fill(&polygon(&[&square(0.0, 3.0), &reversed(square(1.0, 2.0))]), 1.0, 0.0);
        assert_eq!(*hole.coverage, [255, 255, 255, 255, 0, 255, 255, 255, 255]);
        let overlap = fill(&polygon(&[&square(0.0, 3.0), &square(1.0, 2.0)]), 1.0, 0.0);
        assert!(overlap.coverage.iter().all(|c| *c == 255));
    }

    #[test]
    fn curves_enclose_the_right_area() {
        let ink = |mask: &Mask| mask.coverage.iter().map(|c| f32::from(*c)).sum::<f32>() / 255.0;
        // A parabola over 20 units, 10 high: two thirds of 20 x 10. (Lines
        // cut the corners of a curve, here by at most 0.15 x 24.)
        let mut outline = Outline::default();
        outline.move_to(Point::new(0.0, 0.0));
        outline.quad_to(Point::new(10.0, 20.0), Point::new(20.0, 0.0));
        outline.close();
        assert!((ink(&fill(&outline, 1.0, 0.0)) - 400.0 / 3.0).abs() < 3.6);
        // A circle of radius 10.
        const K: f32 = 5.522_847_5;
        let mut outline = Outline::default();
        let p = Point::new;
        outline.move_to(p(10.0, 0.0));
        outline.cubic_to(p(10.0, K), p(K, 10.0), p(0.0, 10.0));
        outline.cubic_to(p(-K, 10.0), p(-10.0, K), p(-10.0, 0.0));
        outline.cubic_to(p(-10.0, -K), p(-K, -10.0), p(0.0, -10.0));
        outline.cubic_to(p(K, -10.0), p(10.0, -K), p(10.0, 0.0));
        outline.close();
        assert!((ink(&fill(&outline, 1.0, 0.25)) - 314.16).abs() < 2.5);
    }

    #[test]
    fn nothing_and_too_much_are_refused() {
        let mut rasterizer = Rasterizer::default();
        let line = polygon(&[&[(0.0, 0.0), (10.0, 0.0)]]);
        assert!(rasterizer.fill(&Outline::default(), 1.0, 1, 0.0).is_none());
        assert!(rasterizer.fill(&line, 1.0, 1, 0.0).is_none());
        let square = polygon(&[&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]]);
        for scale in [1000.0, f32::INFINITY, f32::NAN, 0.0] {
            assert!(rasterizer.fill(&square, scale, 1, 0.0).is_none(), "scale {scale}");
        }
        assert!(rasterizer.fill(&square, 1.0, 0, 0.0).is_none(), "no em");
        // 700 units of 1000 at 90 pixels are 63 pixels, not a hair more.
        let tall = polygon(&[&[(0.0, 0.0), (700.0, 0.0), (700.0, 700.0), (0.0, 700.0)]]);
        assert_eq!(rasterizer.fill(&tall, 90.0, 1000, 0.0).map(|mask| (mask.width, mask.height)), Some((63, 63)));
        // A large glyph does not leave its memory behind.
        assert!(rasterizer.fill(&square, 40.0, 1, 0.0).is_some());
        assert_eq!(rasterizer.cells.capacity(), 0);
        assert!(rasterizer.fill(&square, 2.0, 1, 0.0).is_some());
        assert!(rasterizer.cells.capacity() > 0);
    }
}
