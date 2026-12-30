//! Small anti-aliased icons drawn from simple shapes.
//!
//! An icon is a predicate over points ("is this point inside?") in a box
//! of 20 x 20 units. It is sampled into a coverage mask once per size and
//! painted like a glyph in any colour, so edges are smooth at any display
//! scale and no image files or icon fonts are needed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use caute_draw::{shape_mask, Canvas, Color, Point};

/// Icons are designed in a box of this many units.
const BOX: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Close,
    Check,
    /// Two ticks: delivered.
    DoubleCheck,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    ArrowLeft,
    ArrowUp,
    /// An arrow onto a line.
    Download,
    Plus,
    Search,
    /// Three bars.
    Menu,
    /// Three dots, one above another.
    More,
    /// A paper clip.
    Attach,
    File,
    Folder,
    Image,
    Lock,
    Reply,
    Edit,
    Trash,
    Copy,
    User,
    Group,
    Info,
    Warning,
    Clock,
    Smile,
    Settings,
    /// A microphone: a voice message.
    Mic,
    /// A triangle pointing right: a video, something to play.
    Play,
}

impl Icon {
    pub const ALL: [Icon; 32] = [
        Icon::Close,
        Icon::Check,
        Icon::DoubleCheck,
        Icon::ChevronLeft,
        Icon::ChevronRight,
        Icon::ChevronUp,
        Icon::ChevronDown,
        Icon::ArrowLeft,
        Icon::ArrowUp,
        Icon::Download,
        Icon::Plus,
        Icon::Search,
        Icon::Menu,
        Icon::More,
        Icon::Attach,
        Icon::File,
        Icon::Folder,
        Icon::Image,
        Icon::Lock,
        Icon::Reply,
        Icon::Edit,
        Icon::Trash,
        Icon::Copy,
        Icon::User,
        Icon::Group,
        Icon::Info,
        Icon::Warning,
        Icon::Clock,
        Icon::Smile,
        Icon::Settings,
        Icon::Mic,
        Icon::Play,
    ];
}

type P = (f32, f32);

/// Within `width / 2` of the segment `a`-`b` (a line with round ends).
fn seg((x, y): P, a: P, b: P, width: f32) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length2 = dx * dx + dy * dy;
    let t = if length2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / length2).clamp(0.0, 1.0) } else { 0.0 };
    (x - (a.0 + t * dx)).hypot(y - (a.1 + t * dy)) <= width / 2.0
}

/// On any of the segments joining consecutive points.
fn path(p: P, points: &[P], width: f32) -> bool {
    points.windows(2).any(|pair| seg(p, pair[0], pair[1], width))
}

fn disc((x, y): P, c: P, r: f32) -> bool {
    (x - c.0).hypot(y - c.1) <= r
}

fn ring((x, y): P, c: P, r: f32, width: f32) -> bool {
    ((x - c.0).hypot(y - c.1) - r).abs() <= width / 2.0
}

/// In the rectangle `x0..x1` x `y0..y1` with corners rounded by `radius`.
fn rrect((x, y): P, (x0, y0, x1, y1): (f32, f32, f32, f32), radius: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let dx = (x0 + radius - x).max(x - (x1 - radius)).max(0.0);
    let dy = (y0 + radius - y).max(y - (y1 - radius)).max(0.0);
    dx * dx + dy * dy <= radius * radius
}

/// The outline of [`rrect`], `width` thick, inside it.
fn frame(p: P, b: (f32, f32, f32, f32), radius: f32, width: f32) -> bool {
    let inner = (b.0 + width, b.1 + width, b.2 - width, b.3 - width);
    rrect(p, b, radius) && !rrect(p, inner, (radius - width).max(0.0))
}

const W: f32 = 1.7;

fn inside(icon: Icon, p: P) -> bool {
    let (x, y) = p;
    match icon {
        Icon::Close => seg(p, (5.5, 5.5), (14.5, 14.5), W) || seg(p, (14.5, 5.5), (5.5, 14.5), W),
        Icon::Check => path(p, &[(4.5, 10.5), (8.3, 14.3), (15.5, 6.0)], W),
        Icon::DoubleCheck => {
            path(p, &[(2.0, 10.5), (5.5, 14.0), (12.0, 6.2)], 1.5)
                || path(p, &[(9.0, 12.4), (10.6, 14.0), (17.5, 6.2)], 1.5)
        }
        Icon::ChevronLeft => path(p, &[(12.0, 5.0), (7.0, 10.0), (12.0, 15.0)], W),
        Icon::ChevronRight => path(p, &[(8.0, 5.0), (13.0, 10.0), (8.0, 15.0)], W),
        Icon::ChevronUp => path(p, &[(5.0, 12.5), (10.0, 7.5), (15.0, 12.5)], W),
        Icon::ChevronDown => path(p, &[(5.0, 7.5), (10.0, 12.5), (15.0, 7.5)], W),
        Icon::ArrowLeft => seg(p, (4.5, 10.0), (15.5, 10.0), W) || path(p, &[(9.0, 5.5), (4.5, 10.0), (9.0, 14.5)], W),
        Icon::ArrowUp => seg(p, (10.0, 4.5), (10.0, 15.5), W) || path(p, &[(5.5, 9.0), (10.0, 4.5), (14.5, 9.0)], W),
        Icon::Download => {
            seg(p, (10.0, 3.5), (10.0, 12.5), W)
                || path(p, &[(6.0, 8.5), (10.0, 12.5), (14.0, 8.5)], W)
                || seg(p, (4.5, 16.0), (15.5, 16.0), W)
        }
        Icon::Plus => seg(p, (10.0, 4.5), (10.0, 15.5), W) || seg(p, (4.5, 10.0), (15.5, 10.0), W),
        Icon::Search => ring(p, (9.0, 9.0), 4.8, W) || seg(p, (12.6, 12.6), (16.2, 16.2), W + 0.3),
        Icon::Menu => [6.0, 10.0, 14.0].iter().any(|&row| seg(p, (4.5, row), (15.5, row), W)),
        Icon::More => [5.0, 10.0, 15.0].iter().any(|&row| disc(p, (10.0, row), 1.5)),
        Icon::Attach => {
            // A clip seen at 45 degrees: three parallel strokes joined
            // by two round bends.
            let (u, v) = ((x + y) * 0.707 - 14.14, (y - x) * 0.707);
            let stroke = |offset: f32, from: f32, to: f32| (v - offset).abs() <= 0.75 && u >= from && u <= to;
            let bend = |centre_u: f32, centre_v: f32, r: f32, right: bool| {
                ((u - centre_u).hypot(v - centre_v) - r).abs() <= 0.75 && ((u > centre_u) == right)
            };
            stroke(-3.0, -5.0, 5.0)
                || stroke(0.0, -3.0, 5.0)
                || stroke(2.5, -5.0, 3.0)
                || bend(5.0, -1.5, 1.5, true)
                || bend(-5.0, -0.25, 2.75, false)
        }
        Icon::File => {
            frame(p, (4.5, 2.5, 15.5, 17.5), 1.8, 1.5)
                || [7.0, 10.0, 13.0].iter().any(|&row| seg(p, (7.5, row), (12.5, row), 1.2))
        }
        Icon::Folder => {
            frame(p, (2.5, 5.5, 17.5, 16.5), 1.8, 1.5) || (rrect(p, (2.5, 3.5, 9.5, 7.0), 1.5) && y <= 6.0)
        }
        Icon::Image => {
            frame(p, (2.5, 3.5, 17.5, 16.5), 1.8, 1.5)
                || disc(p, (7.0, 7.8), 1.4)
                || (path(p, &[(4.5, 14.0), (8.5, 10.0), (11.5, 13.0), (13.5, 11.0), (15.8, 13.5)], 1.4))
        }
        Icon::Lock => {
            rrect(p, (4.5, 9.0, 15.5, 17.5), 1.8) || (ring(p, (10.0, 8.0), 3.4, 1.6) && y <= 9.5)
                || (seg(p, (6.6, 8.0), (6.6, 9.5), 1.6) || seg(p, (13.4, 8.0), (13.4, 9.5), 1.6))
        }
        Icon::Reply => {
            path(p, &[(8.5, 5.0), (4.0, 9.5), (8.5, 14.0)], W)
                || path(p, &[(4.0, 9.5), (12.0, 9.5), (15.0, 11.0), (16.0, 14.5)], W)
        }
        Icon::Edit => {
            seg(p, (7.0, 13.0), (14.0, 6.0), 3.0)
                || path(p, &[(4.2, 15.8), (5.6, 12.2)], 1.2)
                || path(p, &[(4.2, 15.8), (7.8, 14.4)], 1.2)
        }
        Icon::Trash => {
            frame(p, (5.5, 6.5, 14.5, 17.5), 1.6, 1.5) && y > 7.2
                || seg(p, (4.0, 6.0), (16.0, 6.0), 1.5)
                || seg(p, (8.0, 3.5), (12.0, 3.5), 1.5)
                || seg(p, (8.6, 9.5), (8.6, 14.5), 1.2)
                || seg(p, (11.4, 9.5), (11.4, 14.5), 1.2)
        }
        Icon::Copy => {
            let front = (7.0, 6.5, 16.5, 17.5);
            frame(p, front, 1.8, 1.5) || (frame(p, (3.5, 2.5, 13.0, 13.5), 1.8, 1.5) && !rrect(p, front, 1.8))
        }
        Icon::User => disc(p, (10.0, 6.8), 3.3) || (disc(p, (10.0, 18.5), 7.0) && y <= 16.5),
        Icon::Group => {
            disc(p, (7.2, 7.2), 2.8)
                || (disc(p, (7.2, 17.5), 5.6) && y <= 16.0)
                || ((disc(p, (13.6, 7.8), 2.3) || (disc(p, (13.6, 17.0), 4.6) && y <= 16.0))
                    && !disc(p, (7.2, 7.2), 3.6)
                    && !disc(p, (7.2, 17.5), 6.4))
        }
        Icon::Info => {
            ring(p, (10.0, 10.0), 7.2, 1.5) || seg(p, (10.0, 9.3), (10.0, 13.8), 1.7) || disc(p, (10.0, 6.4), 1.05)
        }
        Icon::Warning => {
            path(p, &[(10.0, 3.5), (17.0, 16.0), (3.0, 16.0), (10.0, 3.5)], 1.5)
                || seg(p, (10.0, 8.2), (10.0, 11.8), 1.6)
                || disc(p, (10.0, 13.9), 0.95)
        }
        Icon::Clock => ring(p, (10.0, 10.0), 7.0, 1.5) || path(p, &[(10.0, 5.8), (10.0, 10.0), (13.0, 11.8)], 1.5),
        Icon::Smile => {
            ring(p, (10.0, 10.0), 7.2, 1.5)
                || disc(p, (7.4, 8.2), 1.05)
                || disc(p, (12.6, 8.2), 1.05)
                || (ring(p, (10.0, 9.6), 4.2, 1.4) && y >= 11.6)
        }
        Icon::Settings => {
            [(6.0, 12.5), (10.0, 7.0), (14.0, 11.5)].iter().any(|&(row, knob)| {
                (seg(p, (3.5, row), (16.5, row), 1.4) && (x - knob).abs() > 2.6) || ring(p, (knob, row), 1.9, 1.3)
            })
        }
        Icon::Mic => {
            seg(p, (10.0, 5.0), (10.0, 9.5), 5.0)
                || (ring(p, (10.0, 9.0), 5.2, 1.5) && y >= 9.0)
                || seg(p, (10.0, 14.2), (10.0, 17.0), 1.5)
                || seg(p, (7.0, 17.0), (13.0, 17.0), 1.5)
        }
        Icon::Play => {
            // Inside the triangle (6,4)-(6,16)-(15.5,10).
            x >= 6.0 && (y - 10.0).abs() <= (15.5 - x) * 6.0 / 9.5
        }
    }
}

#[derive(Debug)]
pub(crate) struct IconMask {
    mask: Vec<u8>,
    width: u32,
    height: u32,
}

/// Rasterised icons by size. A window uses a handful of sizes, so this
/// stays at a few kilobytes.
#[derive(Debug, Default)]
pub struct IconCache {
    masks: RefCell<HashMap<(Icon, u16), Rc<IconMask>>>,
}

impl IconCache {
    fn get(&self, icon: Icon, size: u16) -> Rc<IconMask> {
        let mut masks = self.masks.borrow_mut();
        Rc::clone(masks.entry((icon, size)).or_insert_with(|| {
            let scale = f32::from(size) / BOX;
            let side = f32::from(size);
            let (mask, width, height) = shape_mask(0.0, 0.0, side, side, |x, y| inside(icon, (x / scale, y / scale)));
            Rc::new(IconMask { mask, width, height })
        }))
    }

    /// Draw `icon` in a square of `size` pixels centred on `center`.
    pub fn draw(&self, canvas: &mut Canvas<'_>, icon: Icon, center: Point, size: i32, color: Color) {
        let size = size.clamp(1, 512);
        let mask = self.get(icon, size as u16);
        canvas.blend_mask(center.x - size / 2, center.y - size / 2, mask.width, mask.height, &mask.mask, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_something_inside_its_box() {
        let cache = IconCache::default();
        for icon in Icon::ALL {
            for size in [12, 20, 40] {
                let mask = cache.get(icon, size);
                assert_eq!((mask.width, mask.height), (u32::from(size), u32::from(size)));
                // At small sizes a thin stroke may straddle two pixel rows.
                let ink = mask.mask.iter().filter(|&&c| c > 60).count();
                let area = usize::from(size) * usize::from(size);
                assert!(ink * 100 > area * 4 && ink * 100 < area * 70, "{icon:?} at {size}: {ink} of {area}");
            }
            // Nothing touches the outermost unit of the box: icons do not
            // look cut off.
            for edge in [0.3, 19.7] {
                for along in 0..40 {
                    let t = along as f32 / 2.0;
                    assert!(!inside(icon, (edge, t)) && !inside(icon, (t, edge)), "{icon:?}");
                }
            }
        }
    }

    #[test]
    fn masks_are_cached() {
        let cache = IconCache::default();
        assert!(Rc::ptr_eq(&cache.get(Icon::Check, 20), &cache.get(Icon::Check, 20)));
        let mut pixels = vec![0u32; 400];
        let mut canvas = Canvas::new(&mut pixels, 20, 20).unwrap();
        cache.draw(&mut canvas, Icon::Close, Point::new(10, 10), 20, Color::WHITE);
        assert_eq!(pixels[10 * 20 + 10], 0x00FF_FFFF, "the cross passes through the centre");
        assert_eq!(pixels[0], 0);
    }
}
