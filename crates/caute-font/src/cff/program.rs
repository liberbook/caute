//! Glyph programs ("Type 2 charstrings"): a small stack machine whose
//! operators draw lines and curves. Hints are passed over.

use super::dict::small_number;
use super::{Cff, Index, Kind, Part};
use crate::limits::{Budget, OPERANDS, SUBROUTINE_DEPTH};
use crate::outline::{OutlineSink, Point};
use crate::read::Reader;
use crate::GlyphId;

/// Run the program of a glyph. `None` if there is none or it is damaged.
pub(super) fn run<S: OutlineSink>(font: &Cff, table: &[u8], part: &Part, glyph: GlyphId, sink: &mut S) -> Option<()> {
    let program = font.glyphs.get(table, u32::from(glyph.0))?;
    let mut machine = Machine {
        font,
        table,
        subrs: part.subrs,
        variation: part.variation,
        stack: Stack { values: [0.0; OPERANDS], len: 0 },
        stems: 0,
        pen: Pen { at: Point::default(), down: false, sink },
        budget: Budget::for_glyph(),
    };
    machine.run(program, 0)?;
    machine.pen.lift();
    Some(())
}

/// Whether the glyph goes on after a subroutine.
#[derive(PartialEq, Eq)]
enum Flow {
    Return,
    End,
}

struct Machine<'a, S> {
    font: &'a Cff,
    table: &'a [u8],
    subrs: Index,
    variation: u16,
    stack: Stack,
    /// Number of stem hints so far: a mask has a bit for each.
    stems: usize,
    pen: Pen<'a, S>,
    budget: Budget,
}

impl<S: OutlineSink> Machine<'_, S> {
    fn run(&mut self, program: &[u8], depth: u8) -> Option<Flow> {
        self.budget.spend(u32::try_from(program.len()).ok()?)?;
        let mut code = Reader::new(program);
        while let Some(operator) = code.rest().first().copied() {
            code.skip(1)?;
            match operator {
                // Numbers.
                32..=254 => self.stack.push(small_number(operator, &mut code)? as f32)?,
                28 => self.stack.push(f32::from(code.i16()?))?,
                255 => self.stack.push(code.i32()? as f32 / 65536.0)?,

                // Moving. The first operator of a glyph may have the glyph's
                // width in front of its operands, so they are counted from
                // the end.
                21 => {
                    let [dx, dy] = self.stack.last()?;
                    self.pen.move_by(dx, dy);
                    self.stack.clear();
                }
                22 => {
                    let [dx] = self.stack.last()?;
                    self.pen.move_by(dx, 0.0);
                    self.stack.clear();
                }
                4 => {
                    let [dy] = self.stack.last()?;
                    self.pen.move_by(0.0, dy);
                    self.stack.clear();
                }

                // Drawing.
                5..=8 | 24..=27 | 30 | 31 => {
                    draw(operator, &mut self.pen, self.stack.all())?;
                    self.stack.clear();
                }
                12 => {
                    flex(code.u8()?, &mut self.pen, self.stack.all())?;
                    self.stack.clear();
                }

                // Stem hints, and masks that choose among them. Operands
                // before a mask are stems, too.
                1 | 3 | 18 | 23 => self.count_stems(),
                19 | 20 => {
                    self.count_stems();
                    code.skip(self.stems.div_ceil(8))?;
                }

                // Subroutines.
                10 | 29 => {
                    let subrs = if operator == 10 { self.subrs } else { self.font.global_subrs };
                    let program = subrs.get(self.table, subroutine_number(self.stack.pop()?, subrs.count)?)?;
                    let depth = depth.checked_add(1).filter(|depth| *depth <= SUBROUTINE_DEPTH)?;
                    if self.run(program, depth)? == Flow::End {
                        return Some(Flow::End);
                    }
                }
                11 => return Some(Flow::Return),
                14 => {
                    if let Some([dx, dy, base, accent]) = self.stack.last() {
                        self.accented_letter(Point::new(dx, dy), base, accent, depth)?;
                    }
                    return Some(Flow::End);
                }

                // Variations (`CFF2`).
                15 => self.variation = self.stack.pop()? as u16,
                16 => {
                    let values = self.stack.pop()? as usize;
                    // Each value is followed (after all values) by its
                    // differences; without them it is the default instance.
                    let regions = self.font.regions(self.table, self.variation)?;
                    self.stack.drop(values.checked_mul(regions)?)?;
                }
                _ => return None,
            }
        }
        // `CFF2` programs just stop; so do some of the others.
        Some(Flow::Return)
    }

    fn count_stems(&mut self) {
        // An odd one is the glyph's width.
        self.stems = self.stems.saturating_add(self.stack.all().len() / 2);
        self.stack.clear();
    }

    /// The old way to write "é": two other glyphs, the second moved.
    fn accented_letter(&mut self, offset: Point, base: f32, accent: f32, depth: u8) -> Option<()> {
        // Only in `CFF `, and not nested.
        if !matches!(self.font.kind, Kind::One { .. }) || depth > SUBROUTINE_DEPTH {
            return None;
        }
        for (code, start) in [(base, Point::default()), (accent, offset)] {
            let glyph = self.font.accent_glyph(self.table, code as u8)?;
            let program = self.font.glyphs.get(self.table, u32::from(glyph.0))?;
            self.pen.lift();
            self.pen.at = start;
            self.stack.clear();
            self.stems = 0;
            self.run(program, depth.checked_add(1)?)?;
        }
        Some(())
    }
}

/// Subroutines are numbered around zero, so that small numbers reach more
/// of them.
fn subroutine_number(operand: f32, count: u32) -> Option<u32> {
    let bias = match count {
        0..=1239 => 107,
        1240..=33899 => 1131,
        _ => 32768,
    };
    u32::try_from((operand as i32).checked_add(bias)?).ok()
}

struct Stack {
    values: [f32; OPERANDS],
    len: usize,
}

impl Stack {
    #[inline]
    fn push(&mut self, value: f32) -> Option<()> {
        *self.values.get_mut(self.len)? = value;
        self.len = self.len.saturating_add(1);
        Some(())
    }

    fn pop(&mut self) -> Option<f32> {
        self.len = self.len.checked_sub(1)?;
        self.values.get(self.len).copied()
    }

    fn drop(&mut self, count: usize) -> Option<()> {
        self.len = self.len.checked_sub(count)?;
        Some(())
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    #[inline]
    fn all(&self) -> &[f32] {
        self.values.get(..self.len).unwrap_or(&[])
    }

    fn last<const N: usize>(&self) -> Option<[f32; N]> {
        self.all().last_chunk().copied()
    }
}

/// Draws relative to where it is.
struct Pen<'a, S> {
    at: Point,
    down: bool,
    sink: &'a mut S,
}

impl<S: OutlineSink> Pen<'_, S> {
    #[inline]
    fn step(&mut self, dx: f32, dy: f32) -> Point {
        self.at = Point::new(self.at.x + dx, self.at.y + dy);
        self.at
    }

    fn lift(&mut self) {
        if std::mem::take(&mut self.down) {
            self.sink.close();
        }
    }

    fn move_by(&mut self, dx: f32, dy: f32) {
        self.lift();
        let to = self.step(dx, dy);
        self.sink.move_to(to);
        self.down = true;
    }

    fn line(&mut self, dx: f32, dy: f32) {
        let to = self.step(dx, dy);
        self.sink.line_to(to);
    }

    fn curve(&mut self, [dx1, dy1, dx2, dy2, dx3, dy3]: [f32; 6]) {
        let (control1, control2, to) = (self.step(dx1, dy1), self.step(dx2, dy2), self.step(dx3, dy3));
        self.sink.cubic_to(control1, control2, to);
    }

    /// Lines by pairs; `None` if a number is left over.
    fn lines(&mut self, values: &[f32]) -> Option<()> {
        let (pairs, rest) = values.as_chunks();
        pairs.iter().for_each(|&[dx, dy]| self.line(dx, dy));
        rest.is_empty().then_some(())
    }

    fn curves(&mut self, values: &[f32]) -> Option<()> {
        let (curves, rest) = values.as_chunks();
        curves.iter().for_each(|&curve| self.curve(curve));
        rest.is_empty().then_some(())
    }
}

/// The path operators: abbreviations for lines and curves of which some
/// coordinates do not change.
fn draw<S: OutlineSink>(operator: u8, pen: &mut Pen<'_, S>, values: &[f32]) -> Option<()> {
    if !pen.down {
        return None;
    }
    match operator {
        5 => pen.lines(values),
        // Horizontal and vertical lines in turn.
        6 | 7 => {
            let mut horizontal = operator == 6;
            for &value in values {
                if horizontal { pen.line(value, 0.0) } else { pen.line(0.0, value) }
                horizontal = !horizontal;
            }
            Some(())
        }
        8 => pen.curves(values),
        // Curves, then a line; lines, then a curve.
        24 => {
            let (curves, line) = values.split_last_chunk::<2>()?;
            pen.curves(curves)?;
            pen.lines(line)
        }
        25 => {
            let (lines, curve) = values.split_last_chunk::<6>()?;
            pen.lines(lines)?;
            pen.curve(*curve);
            Some(())
        }
        // Curves that start and end vertical (26) or horizontal (27); an odd
        // number in front is the first step across.
        26 | 27 => {
            let (rest, curves) = values.as_rchunks::<4>();
            let mut across = match rest {
                [] => 0.0,
                [across] => *across,
                _ => return None,
            };
            for &[a, bx, by, c] in curves {
                pen.curve(if operator == 26 { [across, a, bx, by, 0.0, c] } else { [a, across, bx, by, c, 0.0] });
                across = 0.0;
            }
            Some(())
        }
        // Curves that start horizontal and end vertical and the other way
        // round, in turn; one more number bends the very end.
        _ => {
            let mut horizontal = operator == 31;
            let mut left = values;
            while let Some((&[a, bx, by, c], rest)) = left.split_first_chunk() {
                let (bend, rest) = if let [bend] = rest { (*bend, &[][..]) } else { (0.0, rest) };
                pen.curve(if horizontal { [a, 0.0, bx, by, bend, c] } else { [0.0, a, bx, by, c, bend] });
                horizontal = !horizontal;
                left = rest;
            }
            left.is_empty().then_some(())
        }
    }
}

/// Two flat curves that hinting may turn into a line.
fn flex<S: OutlineSink>(operator: u8, pen: &mut Pen<'_, S>, values: &[f32]) -> Option<()> {
    if !pen.down {
        return None;
    }
    let (first, second) = match (operator, values) {
        // The last number is the depth from which it matters.
        (35, &[ax, ay, bx, by, cx, cy, dx, dy, ex, ey, fx, fy, _]) => ([ax, ay, bx, by, cx, cy], [dx, dy, ex, ey, fx, fy]),
        (34, &[ax, bx, by, cx, dx, ex, fx]) => ([ax, 0.0, bx, by, cx, 0.0], [dx, 0.0, ex, -by, fx, 0.0]),
        (36, &[ax, ay, bx, by, cx, dx, ex, ey, fx]) => ([ax, ay, bx, by, cx, 0.0], [dx, 0.0, ex, ey, fx, -(ay + by + ey)]),
        // The end is level with the start in the direction it moved less.
        (37, &[ax, ay, bx, by, cx, cy, dx, dy, ex, ey, last]) => {
            let (x, y) = (ax + bx + cx + dx + ex, ay + by + cy + dy + ey);
            let (fx, fy) = if x.abs() > y.abs() { (last, -y) } else { (-x, last) };
            ([ax, ay, bx, by, cx, cy], [dx, dy, ex, ey, fx, fy])
        }
        _ => return None,
    };
    pen.curve(first);
    pen.curve(second);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::{Command, Outline};

    /// An index with one-byte offsets.
    fn index(items: &[&[u8]], wide: bool) -> Vec<u8> {
        let count = items.len() as u32;
        let mut out = if wide { count.to_be_bytes().to_vec() } else { (count as u16).to_be_bytes().to_vec() };
        if items.is_empty() {
            return out;
        }
        out.extend([1, 1]);
        let mut offset = 1;
        for item in items {
            offset += item.len() as u8;
            out.push(offset);
        }
        out.extend(items.concat());
        out
    }

    /// A `CFF ` table with these glyphs and global subroutines.
    fn font(glyphs: &[&[u8]], subrs: &[&[u8]]) -> Vec<u8> {
        let subrs = index(subrs, false);
        // Header 4, names 2, settings 2 + 3 + 4, strings 2.
        let at = 4 + 2 + 9 + 2 + subrs.len() as u16;
        let [high, low] = at.to_be_bytes();
        let mut out = vec![1, 0, 4, 1, 0, 0];
        out.extend(index(&[&[28, high, low, 17]], false));
        out.extend([0, 0]);
        out.extend(subrs);
        out.extend(index(glyphs, false));
        out
    }

    fn outline(table: &[u8], glyph: u16) -> Option<Vec<Command>> {
        let font = Cff::read(table, crate::read::Span { start: 0, end: table.len() })?;
        let mut outline = Outline::default();
        font.outline(table, GlyphId(glyph), &mut outline).map(|()| outline.commands().to_vec())
    }

    /// One byte for a number from -107 to 107.
    fn n(value: i32) -> u8 {
        (value + 139) as u8
    }

    fn draw_one(program: &[u8]) -> Option<Vec<Command>> {
        outline(&font(&[program], &[]), 0)
    }

    fn p(x: i32, y: i32) -> Point {
        Point::new(x as f32, y as f32)
    }

    #[test]
    fn path_operators_draw_lines_and_curves() {
        // A width in front of the first move; then 10 across, 20 up, 5 back.
        let commands = draw_one(&[n(50), n(1), n(2), 21, n(10), n(20), n(-5), 6, 14]).unwrap();
        assert_eq!(commands, [Command::Move(p(1, 2)), Command::Line(p(11, 2)), Command::Line(p(11, 22)), Command::Line(p(6, 22)), Command::Line(p(1, 2))]);
        let end = |program: &[u8]| {
            let commands = draw_one(&[&[n(0), n(0), 21], program, &[14]].concat())?;
            commands.iter().rev().nth(1).copied()
        };
        let c = |a, b, c| Some(Command::Cubic(a, b, c));
        assert_eq!(end(&[n(1), n(2), n(3), n(4), n(5), n(6), 8]), c(p(1, 2), p(4, 6), p(9, 12)));
        assert_eq!(end(&[n(9), n(1), n(2), n(3), n(4), 26]), c(p(9, 1), p(11, 4), p(11, 8)));
        assert_eq!(end(&[n(9), n(1), n(2), n(3), n(4), 27]), c(p(1, 9), p(3, 12), p(7, 12)));
        assert_eq!(end(&[n(1), n(2), n(3), n(4), n(9), 31]), c(p(1, 0), p(3, 3), p(12, 7)));
        assert_eq!(end(&[n(1), n(2), n(3), n(4), n(9), 30]), c(p(0, 1), p(2, 4), p(6, 13)));
        assert_eq!(end(&[n(1), n(1), n(1), n(2), n(3), n(4), n(5), n(6), 25]), c(p(2, 3), p(5, 7), p(10, 13)));
        assert_eq!(end(&[n(1), n(2), n(3), n(4), n(5), n(6), n(1), n(1), 24]), Some(Command::Line(p(10, 13))));
        assert_eq!(end(&[n(1), n(2), n(3), n(4), n(5), n(6), n(7), 12, 34]), c(p(12, 3), p(18, 0), p(25, 0)));
        assert_eq!(end(&[n(9), n(1), n(9), n(1), n(9), n(1), n(9), n(1), n(9), n(1), n(5), 12, 37]), c(p(36, 4), p(45, 5), p(50, 0)));
        assert_eq!(end(&[n(1), 5]), None, "half a line");
        assert_eq!(draw_one(&[n(1), n(1), 5, 14]), None, "a line from nowhere");
        assert_eq!(draw_one(&[n(1), n(1), 21, 12, 9, 14]), None, "an arithmetic operator");
    }

    #[test]
    fn hints_are_counted_and_passed_over() {
        // Four stems before the mask and five with it: two bytes of mask,
        // which would otherwise be read as operators.
        let stems = [n(1), n(1), n(1), n(1), n(1), n(1), n(1), n(1), 18];
        let more = [n(1), n(1), n(1), n(1), n(1), n(1), n(1), n(1), n(1), n(1), 19, 0, 0];
        let program = [&stems[..], &more, &[n(3), 22, n(4), 7, 14]].concat();
        assert_eq!(draw_one(&program).unwrap()[..2], [Command::Move(p(3, 0)), Command::Line(p(3, 4))]);
    }

    #[test]
    fn subroutines_return_or_end_the_glyph() {
        let subrs: [&[u8]; 3] = [&[n(7), n(7), 5, 11], &[14, n(1), n(1), 5], &[n(2 - 107), 29]];
        let call = |number: i32| [n(number - 107), 29];
        let glyph = [&[n(1), 22][..], &call(0), &call(1), &[n(9), 6]].concat();
        let table = font(&[&glyph, &[&[n(1), 22][..], &call(2)].concat()], &subrs);
        assert_eq!(outline(&table, 0).unwrap(), [Command::Move(p(1, 0)), Command::Line(p(8, 7)), Command::Line(p(1, 0))]);
        assert_eq!(outline(&table, 1), None, "a subroutine that calls itself");
        assert_eq!(outline(&table, 2), None, "no such glyph");
    }

    #[test]
    fn subroutines_that_multiply_are_given_up() {
        // Each of ten calls the next one twenty times.
        let programs: Vec<Vec<u8>> = (1..=10).map(|next| [n(next - 107), 29].repeat(20)).collect();
        let mut subrs: Vec<&[u8]> = programs.iter().map(Vec::as_slice).collect();
        subrs.push(&[]);
        let table = {
            // The subroutines take more than one byte of offset.
            let mut index = vec![0, 11, 2];
            let mut offset = 1u16;
            index.extend(offset.to_be_bytes());
            for subr in &subrs {
                offset += subr.len() as u16;
                index.extend(offset.to_be_bytes());
            }
            index.extend(subrs.concat());
            let at = 17 + index.len() as u16;
            let [high, low] = at.to_be_bytes();
            let mut table = vec![1, 0, 4, 1, 0, 0, 0, 1, 1, 1, 5, 28, high, low, 17, 0, 0];
            table.extend(index);
            table.extend([0, 1, 1, 1, 3, n(-107), 29]);
            table
        };
        assert!(Cff::read(&table, crate::read::Span { start: 0, end: table.len() }).is_some());
        assert_eq!(outline(&table, 0), None);
    }

    #[test]
    fn an_accented_letter_is_two_glyphs() {
        // Names by number: glyph 34 is "A", 125 the acute accent.
        let mut glyphs: Vec<&[u8]> = vec![&[14]; 126];
        let (letter, accent) = ([n(1), 22, n(2), 6, 14], [n(3), 4, n(4), 7, 14]);
        (glyphs[34], glyphs[125]) = (&letter, &accent);
        // Offset (20, 30), "A" is 65 and the accent 194.
        let both = [n(20), n(30), n(65), 247, 194 - 108, 14];
        glyphs[0] = &both;
        assert_eq!(
            outline(&font(&glyphs, &[]), 0).unwrap(),
            [
                Command::Move(p(1, 0)),
                Command::Line(p(3, 0)),
                Command::Line(p(1, 0)),
                Command::Move(p(20, 33)),
                Command::Line(p(20, 37)),
                Command::Line(p(20, 33)),
            ]
        );
    }

    #[test]
    fn variations_are_read_at_the_default_instance() {
        // One list of two regions; its glyph blends one value.
        let store: &[u8] = &[0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 12, 0, 0, 0, 0, 0, 2];
        let glyphs = index(&[&[n(5), n(50), n(60), n(1), 16, 22, n(7), 6]], true);
        // Header 5, settings 13, no subroutines 4, then the parts.
        let glyphs_at = 5 + 13 + 4;
        let store_at = glyphs_at + glyphs.len();
        let parts_at = store_at + store.len();
        let mut table = vec![2, 0, 5, 0, 13];
        table.extend([28, 0, glyphs_at as u8, 17, 28, 0, store_at as u8, 24, 28, 0, parts_at as u8, 12, 36]);
        table.extend([0, 0, 0, 0]);
        table.extend(glyphs);
        table.extend(store);
        table.extend(index(&[&[]], true));
        assert_eq!(outline(&table, 0).unwrap(), [Command::Move(p(5, 0)), Command::Line(p(12, 0)), Command::Line(p(5, 0))]);
    }
}
