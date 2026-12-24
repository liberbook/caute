//! The shape of a glyph: who receives it, and the usual receiver.

/// A point in font units, y upwards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub(crate) fn middle(self, other: Self) -> Self {
        Self::new((self.x + other.x) * 0.5, (self.y + other.y) * 0.5)
    }
}

/// Receives the outline of a glyph, contour by contour. Every contour
/// starts with [`move_to`](OutlineSink::move_to) and ends with
/// [`close`](OutlineSink::close), which stands for a straight line back to
/// its start.
pub trait OutlineSink {
    fn move_to(&mut self, to: Point);
    fn line_to(&mut self, to: Point);
    /// A quadratic curve (TrueType).
    fn quad_to(&mut self, control: Point, to: Point);
    /// A cubic curve (PostScript).
    fn cubic_to(&mut self, control1: Point, control2: Point, to: Point);
    fn close(&mut self);
}

/// One step of an [`Outline`]. The start of each is the end of the previous.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Cubic(Point, Point, Point),
}

/// A box in font units around all points, control points included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

/// Keeps an outline. Made to be reused: [`clear`](Outline::clear) keeps the
/// memory.
#[derive(Debug, Clone, Default)]
pub struct Outline {
    commands: Vec<Command>,
    start: Point,
    bounds: Option<Bounds>,
}

impl Outline {
    pub fn clear(&mut self) {
        self.commands.clear();
        self.bounds = None;
    }

    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    /// `None` for an outline that covers nothing.
    pub fn bounds(&self) -> Option<Bounds> {
        self.bounds.filter(|b| b.min.x < b.max.x && b.min.y < b.max.y)
    }

    fn push(&mut self, command: Command, points: &[Point]) {
        self.commands.push(command);
        let bounds = self.bounds.get_or_insert(Bounds {
            min: Point::new(f32::INFINITY, f32::INFINITY),
            max: Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
        });
        for point in points {
            bounds.min = Point::new(bounds.min.x.min(point.x), bounds.min.y.min(point.y));
            bounds.max = Point::new(bounds.max.x.max(point.x), bounds.max.y.max(point.y));
        }
    }
}

impl OutlineSink for Outline {
    fn move_to(&mut self, to: Point) {
        self.start = to;
        self.push(Command::Move(to), &[to]);
    }

    fn line_to(&mut self, to: Point) {
        self.push(Command::Line(to), &[to]);
    }

    fn quad_to(&mut self, control: Point, to: Point) {
        self.push(Command::Quad(control, to), &[control, to]);
    }

    fn cubic_to(&mut self, control1: Point, control2: Point, to: Point) {
        self.push(Command::Cubic(control1, control2, to), &[control1, control2, to]);
    }

    fn close(&mut self) {
        self.commands.push(Command::Line(self.start));
    }
}
