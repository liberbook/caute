//! `glyf` and `loca`: TrueType outlines.

use crate::limits::{Budget, COMPONENT_DEPTH, COMPONENT_WORK};
use crate::metrics::Head;
use crate::outline::{OutlineSink, Point};
use crate::read::{be16, u16_at, u32_at, Reader, Span};
use crate::GlyphId;

/// Where the glyphs of a font lie.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Glyphs {
    glyf: Span,
    loca: Span,
    long_offsets: bool,
}

impl Glyphs {
    pub fn new(glyf: Span, loca: Span, head: &Head) -> Self {
        Self { glyf, loca, long_offsets: head.long_offsets }
    }

    /// Hand the outline of a glyph to `sink`. `None` if the glyph has none
    /// or it is damaged; the sink may then have received a part of it.
    pub fn outline<S: OutlineSink>(&self, data: &[u8], glyph: GlyphId, sink: &mut S) -> Option<()> {
        let program = self.program(data, glyph)?;
        let mut reading = Reading { glyphs: self, data, sink, budget: Budget::for_glyph() };
        reading.glyph(program, &Transform::IDENTITY, 0)
    }

    /// The bytes describing a glyph; `None` if it is empty or out of range.
    fn program<'a>(&self, data: &'a [u8], glyph: GlyphId) -> Option<&'a [u8]> {
        let loca = self.loca.of(data);
        let index = usize::from(glyph.0);
        let next = index.saturating_add(1);
        let (start, end) = if self.long_offsets {
            let at = |index: usize| u32_at(loca, index.saturating_mul(4)).map(|offset| offset as usize);
            (at(index)?, at(next)?)
        } else {
            // Short offsets are stored halved.
            let at = |index: usize| u16_at(loca, index.saturating_mul(2)).map(|half| usize::from(half).saturating_mul(2));
            (at(index)?, at(next)?)
        };
        self.glyf.of(data).get(start..end).filter(|program| !program.is_empty())
    }
}

/// Places the points of a component in the glyph that uses it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Transform {
    xx: f32,
    yx: f32,
    xy: f32,
    yy: f32,
    dx: f32,
    dy: f32,
}

impl Transform {
    const IDENTITY: Self = Self { xx: 1.0, yx: 0.0, xy: 0.0, yy: 1.0, dx: 0.0, dy: 0.0 };

    #[inline]
    fn apply(&self, x: f32, y: f32) -> Point {
        Point::new(self.xx * x + self.xy * y + self.dx, self.yx * x + self.yy * y + self.dy)
    }

    /// `inner` first, then `self`.
    fn after(&self, inner: &Self) -> Self {
        let place = |x, y| Point::new(self.xx * x + self.xy * y, self.yx * x + self.yy * y);
        let (x_axis, y_axis) = (place(inner.xx, inner.yx), place(inner.xy, inner.yy));
        let origin = self.apply(inner.dx, inner.dy);
        Self { xx: x_axis.x, yx: x_axis.y, xy: y_axis.x, yy: y_axis.y, dx: origin.x, dy: origin.y }
    }
}

struct Reading<'a, S> {
    glyphs: &'a Glyphs,
    data: &'a [u8],
    sink: &'a mut S,
    budget: Budget,
}

impl<S: OutlineSink> Reading<'_, S> {
    fn glyph(&mut self, program: &[u8], place: &Transform, depth: u8) -> Option<()> {
        let mut reader = Reader::new(program);
        let contours = reader.i16()?;
        // The glyph's box; not all fonts have it right, so it is not used.
        reader.skip(8)?;
        match usize::try_from(contours) {
            Ok(0) => Some(()),
            Ok(contours) => self.simple(reader, contours, place),
            Err(_) => self.composite(reader, place, depth),
        }
    }

    fn simple(&mut self, mut reader: Reader<'_>, contours: usize, place: &Transform) -> Option<()> {
        let ends = reader.records::<2>(contours)?;
        let last = be16(ends.last()?);
        // A lone point is an anchor for other glyphs, not a shape.
        if last == 0 {
            return Some(());
        }
        let points = u32::from(last).saturating_add(1);
        self.budget.spend(points)?;
        let instructions = reader.u16()?;
        reader.skip(usize::from(instructions))?;

        // Flags, all x and all y follow one another; how long each part is
        // shows only from the flags.
        let mut flags = Flags::new(reader.rest());
        let (x_size, y_size) = Flags::measure(&mut reader, points)?;
        let mut xs = Reader::new(reader.take(x_size)?);
        let mut ys = Reader::new(reader.take(y_size)?);

        let (mut x, mut y) = (0i16, 0i16);
        let mut next = 0u32;
        for end in ends {
            let after = u32::from(be16(end)).saturating_add(1);
            if after < next {
                return None;
            }
            let mut contour = Contour::default();
            for _ in next..after {
                let flag = flags.next()?;
                x = x.wrapping_add(step(&mut xs, flag & X_SHORT != 0, flag & X_SAME != 0)?);
                y = y.wrapping_add(step(&mut ys, flag & Y_SHORT != 0, flag & Y_SAME != 0)?);
                let point = place.apply(f32::from(x), f32::from(y));
                contour.point(point, flag & ON_CURVE != 0, self.sink);
            }
            contour.finish(self.sink);
            next = after;
        }
        Some(())
    }

    fn composite(&mut self, mut reader: Reader<'_>, place: &Transform, depth: u8) -> Option<()> {
        const WORDS: u16 = 1 << 0;
        const OFFSETS: u16 = 1 << 1;
        const SCALE: u16 = 1 << 3;
        const MORE: u16 = 1 << 5;
        const TWO_SCALES: u16 = 1 << 6;
        const MATRIX: u16 = 1 << 7;

        let depth = depth.checked_add(1).filter(|depth| *depth <= COMPONENT_DEPTH)?;
        loop {
            self.budget.spend(COMPONENT_WORK)?;
            let flags = reader.u16()?;
            let glyph = GlyphId(reader.u16()?);
            let (dx, dy) = if flags & WORDS != 0 {
                (reader.i16()?, reader.i16()?)
            } else {
                (i16::from(reader.i8()?), i16::from(reader.i8()?))
            };
            let mut part = Transform::IDENTITY;
            // Otherwise the numbers name two points to be brought together.
            if flags & OFFSETS != 0 {
                (part.dx, part.dy) = (f32::from(dx), f32::from(dy));
            }
            // 2.14 fixed point.
            let mut factor = || reader.i16().map(|value| f32::from(value) / 16384.0);
            if flags & MATRIX != 0 {
                (part.xx, part.yx, part.xy, part.yy) = (factor()?, factor()?, factor()?, factor()?);
            } else if flags & TWO_SCALES != 0 {
                (part.xx, part.yy) = (factor()?, factor()?);
            } else if flags & SCALE != 0 {
                part.xx = factor()?;
                part.yy = part.xx;
            }
            // A component without a shape (a space) is no damage.
            if let Some(program) = self.glyphs.program(self.data, glyph) {
                self.glyph(program, &place.after(&part), depth)?;
            }
            if flags & MORE == 0 {
                return Some(());
            }
        }
    }
}

const ON_CURVE: u8 = 1 << 0;
const X_SHORT: u8 = 1 << 1;
const Y_SHORT: u8 = 1 << 2;
const REPEAT: u8 = 1 << 3;
/// The coordinate is that of the previous point or, if short, positive.
const X_SAME: u8 = 1 << 4;
const Y_SAME: u8 = 1 << 5;

/// The next difference from the previous coordinate.
#[inline]
fn step(values: &mut Reader<'_>, short: bool, same: bool) -> Option<i16> {
    match (short, same) {
        (true, true) => values.u8().map(i16::from),
        (true, false) => values.u8().map(|value| i16::from(value).wrapping_neg()),
        (false, true) => Some(0),
        (false, false) => values.i16(),
    }
}

/// Point flags with their repetitions unfolded.
struct Flags<'a> {
    reader: Reader<'a>,
    flag: u8,
    repeats: u8,
}

impl<'a> Flags<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { reader: Reader::new(data), flag: 0, repeats: 0 }
    }

    #[inline]
    fn next(&mut self) -> Option<u8> {
        if let Some(left) = self.repeats.checked_sub(1) {
            self.repeats = left;
            return Some(self.flag);
        }
        self.flag = self.reader.u8()?;
        if self.flag & REPEAT != 0 {
            self.repeats = self.reader.u8()?;
        }
        Some(self.flag)
    }

    /// Pass over the flags of `points` points; how many bytes their x and y
    /// take.
    fn measure(reader: &mut Reader<'_>, points: u32) -> Option<(usize, usize)> {
        let size = |short: bool, same: bool| match (short, same) {
            (true, _) => 1usize,
            (false, true) => 0,
            (false, false) => 2,
        };
        let (mut x_size, mut y_size) = (0usize, 0usize);
        let mut left = points;
        while left > 0 {
            let flag = reader.u8()?;
            let times = if flag & REPEAT != 0 { u32::from(reader.u8()?).saturating_add(1) } else { 1 };
            left = left.checked_sub(times)?;
            let times = times as usize;
            x_size = x_size.saturating_add(size(flag & X_SHORT != 0, flag & X_SAME != 0).saturating_mul(times));
            y_size = y_size.saturating_add(size(flag & Y_SHORT != 0, flag & Y_SAME != 0).saturating_mul(times));
        }
        Some((x_size, y_size))
    }
}

/// Turns the points of a contour into lines and curves. Between two control
/// points lies an unwritten point of the curve, half way.
#[derive(Default)]
struct Contour {
    /// Where the pen went down.
    start: Option<Point>,
    /// A control point that came before any point of the curve; it belongs
    /// to the last curve.
    lead: Option<Point>,
    /// The control point waiting for the end of its curve.
    control: Option<Point>,
}

impl Contour {
    #[inline]
    fn point<S: OutlineSink>(&mut self, point: Point, on_curve: bool, sink: &mut S) {
        if self.start.is_none() {
            let start = match (on_curve, self.lead) {
                (true, _) => point,
                (false, Some(lead)) => {
                    self.control = Some(point);
                    lead.middle(point)
                }
                (false, None) => {
                    self.lead = Some(point);
                    return;
                }
            };
            self.start = Some(start);
            sink.move_to(start);
            return;
        }
        let waiting = if on_curve { self.control.take() } else { self.control.replace(point) };
        match (waiting, on_curve) {
            (Some(control), true) => sink.quad_to(control, point),
            (Some(control), false) => sink.quad_to(control, control.middle(point)),
            (None, true) => sink.line_to(point),
            (None, false) => {}
        }
    }

    fn finish<S: OutlineSink>(self, sink: &mut S) {
        let Some(start) = self.start else { return };
        match (self.control, self.lead) {
            (Some(control), Some(lead)) => {
                sink.quad_to(control, control.middle(lead));
                sink.quad_to(lead, start);
            }
            (Some(control), None) | (None, Some(control)) => sink.quad_to(control, start),
            (None, None) => {}
        }
        sink.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::{Command, Outline};

    /// A font of `glyf` and `loca` only.
    fn font(glyphs: &[&[u8]]) -> (Vec<u8>, Glyphs) {
        let mut data: Vec<u8> = glyphs.concat();
        let glyf = Span { start: 0, end: data.len() };
        let mut offset = 0u32;
        data.extend(offset.to_be_bytes());
        for glyph in glyphs {
            offset += glyph.len() as u32;
            data.extend(offset.to_be_bytes());
        }
        let loca = Span { start: glyf.end, end: data.len() };
        (data, Glyphs { glyf, loca, long_offsets: true })
    }

    fn outline(font: &(Vec<u8>, Glyphs), glyph: u16) -> Option<Vec<Command>> {
        let mut outline = Outline::default();
        font.1.outline(&font.0, GlyphId(glyph), &mut outline).map(|()| outline.commands().to_vec())
    }

    /// Header, last point of the only contour, no instructions.
    fn simple(last: u8, rest: &[u8]) -> Vec<u8> {
        [&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, last, 0, 0], rest].concat()
    }

    fn composite(parts: &[u8]) -> Vec<u8> {
        [&[0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0], parts].concat()
    }

    const BOTH_SHORT: u8 = X_SHORT | Y_SHORT | X_SAME | Y_SAME;

    /// (10, 0), (30, 0), (30, 40): three corners.
    fn triangle() -> Vec<u8> {
        let short_x = ON_CURVE | X_SHORT | X_SAME | Y_SAME;
        let short_y = ON_CURVE | X_SAME | Y_SHORT | Y_SAME;
        simple(2, &[short_x | REPEAT, 1, short_y, 10, 20, 40])
    }

    #[test]
    fn corners_become_lines() {
        let p = Point::new;
        let font = font(&[&triangle(), &[]]);
        assert_eq!(
            outline(&font, 0).unwrap(),
            [Command::Move(p(10.0, 0.0)), Command::Line(p(30.0, 0.0)), Command::Line(p(30.0, 40.0)), Command::Line(p(10.0, 0.0))]
        );
        assert_eq!(outline(&font, 1), None, "an empty glyph");
        assert_eq!(outline(&font, 2), None, "no such glyph");
    }

    #[test]
    fn a_contour_of_control_points_only_is_closed() {
        // Four control points around (10, 10): a circle in TrueType's way.
        let p = Point::new;
        let glyph = simple(3, &[BOTH_SHORT, X_SHORT | X_SAME | Y_SAME, X_SAME | Y_SHORT | Y_SAME, X_SHORT | Y_SAME, 0, 20, 20, 0, 20]);
        assert_eq!(
            outline(&font(&[&glyph]), 0).unwrap(),
            [
                Command::Move(p(10.0, 0.0)),
                Command::Quad(p(20.0, 0.0), p(20.0, 10.0)),
                Command::Quad(p(20.0, 20.0), p(10.0, 20.0)),
                Command::Quad(p(0.0, 20.0), p(0.0, 10.0)),
                Command::Quad(p(0.0, 0.0), p(10.0, 0.0)),
                Command::Line(p(10.0, 0.0)),
            ]
        );
    }

    #[test]
    fn components_are_scaled_and_moved() {
        // Glyph 0 at (1, 2), halved, inside a glyph that moves it by (100, 0).
        let half = composite(&[0, 0b1010, 0, 0, 1, 2, 0x20, 0]);
        let moved = composite(&[0, 0b11, 0, 1, 0, 100, 0, 0]);
        let font = font(&[&triangle(), &half, &moved]);
        let commands = outline(&font, 2).unwrap();
        assert_eq!(commands[0], Command::Move(Point::new(106.0, 2.0)));
        assert_eq!(commands[2], Command::Line(Point::new(116.0, 22.0)));
    }

    #[test]
    fn nesting_without_end_is_given_up() {
        // Itself, and a chain in which every glyph uses the next one twice.
        let endless = composite(&[0, 0b10, 0, 0, 0, 0]);
        assert_eq!(outline(&font(&[&endless]), 0), None);
        let twice: Vec<Vec<u8>> =
            (1..=15).map(|next| composite(&[0, 0b100010, 0, next, 0, 0, 0, 0b10, 0, next, 0, 0])).collect();
        let mut glyphs: Vec<&[u8]> = twice.iter().map(Vec::as_slice).collect();
        let triangle = triangle();
        glyphs.push(&triangle);
        assert_eq!(outline(&font(&glyphs), 0), None, "32,768 triangles are over the budget");
        assert!(outline(&font(&glyphs), 8).is_some());
    }

    #[test]
    fn damaged_glyphs_have_no_outline() {
        let whole = triangle();
        for len in 0..whole.len() {
            assert_eq!(outline(&font(&[&whole[..len]]), 0), None, "cut to {len}");
        }
        // Repeated flags beyond the last point.
        assert_eq!(outline(&font(&[&simple(2, &[ON_CURVE | REPEAT | X_SAME | Y_SAME, 9])]), 0), None);
    }
}
