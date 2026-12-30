//! A few words in a small box beside what the pointer rests on.
//!
//! A widget says which part of it can be rested on ([`EventCx::rest_on`],
//! on every pointer move, as with [`EventCx::set_hot`]). When the pointer
//! has stayed there for [`REST`], the widget gets [`Event::PointerRest`] and
//! tells the application, which answers with [`Ui::show_tip`] - at once, or
//! later when it had to find the words. The box goes away when the pointer
//! leaves, at any click, key or turn of the wheel, and when anything opens
//! above the window.
//!
//! The box is painted and nothing else: it is no layer, gets no events, and
//! what is under it stays in reach.
//!
//! [`EventCx::rest_on`]: crate::EventCx::rest_on
//! [`EventCx::set_hot`]: crate::EventCx::set_hot
//! [`Event::PointerRest`]: crate::Event::PointerRest
//! [`Ui::show_tip`]: crate::Ui::show_tip

use std::time::{Duration, Instant};

use caute_draw::{Point, Rect, Size};

use crate::core::{measure, place, Constraints, Id, LayoutCx, PaintCx, Widget};
use crate::layout::{Paint, Panel};
use crate::text::Label;

/// How long the pointer stays before it rests.
pub(crate) const REST: Duration = Duration::from_millis(400);
/// Room between the box and what it is about, and the window's edges.
const GAP: f32 = 4.0;
const MARGIN: f32 = 8.0;
const MAX_WIDTH: f32 = 340.0;
const MAX_LINES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// It rests at this time, if it is still there.
    Waiting(Instant),
    Rested,
    /// Nothing is shown until the pointer has been elsewhere.
    Dismissed,
}

/// Where the pointer stands.
#[derive(Debug, Clone, Copy)]
struct Rest {
    owner: Id,
    zone: Rect,
    stage: Stage,
}

struct Shown<M> {
    text: String,
    widget: Panel<M>,
}

/// The part of [`crate::Ui`] that knows where the pointer rests and what
/// is said there. Methods that take the box off the screen return the area
/// to paint again.
pub(crate) struct Tips<M> {
    rest: Option<Rest>,
    shown: Option<Shown<M>>,
}

impl<M> Default for Tips<M> {
    fn default() -> Self {
        Self { rest: None, shown: None }
    }
}

impl<M: 'static> Tips<M> {
    /// The pointer moved, to this zone of this widget or to none.
    pub(crate) fn point(&mut self, at: Option<(Id, Rect)>, now: Instant) -> Rect {
        if self.rest.map(|rest| (rest.owner, rest.zone)) == at {
            return Rect::ZERO;
        }
        self.rest = at.map(|(owner, zone)| Rest { owner, zone, stage: Stage::Waiting(now + REST) });
        self.hide()
    }

    /// The user went on to something else with the pointer still there.
    pub(crate) fn dismiss(&mut self) -> Rect {
        if let Some(rest) = &mut self.rest {
            rest.stage = Stage::Dismissed;
        }
        self.hide()
    }

    /// Everything was laid out again: something else may be under the
    /// pointer, or the same with other words, so it has to rest anew.
    pub(crate) fn laid_out(&mut self, now: Instant) {
        if let Some(rest) = self.rest.as_mut().filter(|rest| rest.stage != Stage::Dismissed) {
            rest.stage = Stage::Waiting(now + REST);
        }
        self.shown = None;
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        match self.rest?.stage {
            Stage::Waiting(at) => Some(at),
            _ => None,
        }
    }

    /// The time is up: the pointer rests where it stands now. Returns the
    /// widget to tell.
    pub(crate) fn settle(&mut self) -> Option<Id> {
        let rest = self.rest.as_mut()?;
        rest.stage = Stage::Rested;
        Some(rest.owner)
    }

    pub(crate) fn rests(&self) -> bool {
        self.rest.is_some_and(|rest| rest.stage == Stage::Rested)
    }

    pub(crate) fn shown(&self) -> Option<(&str, Rect)> {
        self.shown.as_ref().map(|shown| (shown.text.as_str(), shown.widget.base().rect))
    }

    pub(crate) fn hide(&mut self) -> Rect {
        self.shown.take().map_or(Rect::ZERO, |shown| shown.widget.base().rect)
    }

    /// Shows `text` where the pointer rests; nothing when it does not rest.
    pub(crate) fn show(&mut self, text: &str, cx: &mut LayoutCx<'_>, window: Size) -> Rect {
        let Some(rest) = self.rest.filter(|rest| rest.stage == Stage::Rested) else {
            return Rect::ZERO;
        };
        if self.shown.as_ref().is_some_and(|shown| shown.text == text) {
            return Rect::ZERO;
        }
        let before = self.hide();
        let label = Label::new(text).size(13.0).wrap().max_lines(MAX_LINES);
        let mut widget = Panel::<M>::new(label).padding((9.0, 5.0)).background(Paint::Surface).border(Paint::Border).radius(6.0);
        let margin = cx.theme.px(MARGIN);
        let room = Size::new((window.w - 2 * margin).max(0), (window.h - 2 * margin).max(0));
        let size = measure(&mut widget, cx, Constraints::loose(Size::new(room.w.min(cx.theme.px(MAX_WIDTH)), room.h)));
        let at = origin(rest.zone, size, window, cx.theme.px(GAP), margin);
        place(&mut widget, at.x, at.y);
        let after = widget.base().rect;
        self.shown = Some(Shown { text: text.to_owned(), widget });
        before.union(after)
    }

    pub(crate) fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        if let Some(shown) = &mut self.shown {
            cx.child(&mut shown.widget);
        }
    }
}

/// Where a box of `size` goes: above `zone` (the pointer covers what is
/// below it), under it when there is no room, and always inside the window.
fn origin(zone: Rect, size: Size, window: Size, gap: i32, margin: i32) -> Point {
    let inside = |wanted: i32, extent: i32, window: i32| wanted.min(window - margin - extent).max(margin);
    let above = zone.y - gap - size.h;
    let y = if above >= margin { above } else { zone.bottom() + gap };
    Point::new(inside(zone.x, size.w, window.w), inside(y, size.h, window.h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{LayerKind, Mods, PointerButton, WidgetExt};
    use crate::{column, Anchor, Event, Harness, Key, Label, Pressable, RichSpan, RichText};

    const NEARLY: Duration = Duration::from_millis(399);
    const A_BIT: Duration = Duration::from_millis(2);
    const A: Id = Id::named(1);
    const B: Id = Id::named(2);

    #[derive(Debug, PartialEq, Clone)]
    enum Msg {
        Rest(&'static str),
        Link(u32),
        Click(&'static str),
    }

    fn block(name: &'static str, id: Id) -> impl Widget<Msg> {
        let area = Panel::empty().width(60.0).height(20.0);
        Pressable::new(area).on_click(move || Msg::Click(name)).on_rest(move || Msg::Rest(name)).with_id(id)
    }

    /// Two blocks of 60 x 20 at the left, the first one 100 px down, and a
    /// text with two links under them.
    fn harness() -> Harness<Msg> {
        let links = RichText::new(vec![RichSpan::new("one").link(0), RichSpan::new("  "), RichSpan::new("two").link(1)])
            .on_link(Msg::Link)
            .on_link_rest(|link| Msg::Rest(["one", "two"][link as usize]));
        let root = column::<Msg>()
            .align(crate::CrossAlign::Start)
            .child(Panel::empty().height(100.0))
            .child(block("a", A))
            .child(block("b", B))
            .child(links);
        let mut h = Harness::new(root, 400, 300);
        h.render();
        h
    }

    /// The pointer rests on the first block, and the application answers.
    fn shown() -> Harness<Msg> {
        let mut h = harness();
        h.pointer_move(10, 110);
        h.advance(REST);
        assert_eq!(h.messages(), [Msg::Rest("a")]);
        h.ui.show_tip("who");
        assert!(h.ui.tip().is_some());
        h
    }

    #[test]
    fn the_pointer_rests_after_a_moment_and_is_reported_once() {
        let mut h = harness();
        h.pointer_move(10, 110);
        h.advance(NEARLY);
        assert!(h.messages().is_empty());
        h.ui.show_tip("too early");
        assert_eq!((h.ui.tip(), h.ui.pointer_rests()), (None, false));
        // Moving within the block goes on resting.
        h.pointer_move(20, 115);
        h.advance(A_BIT);
        assert_eq!(h.messages(), [Msg::Rest("a")]);
        assert!(h.ui.pointer_rests());
        h.pointer_move(10, 110);
        h.advance(REST * 5);
        assert!(h.messages().is_empty());
        assert!(h.ui.next_deadline().is_none(), "nothing wakes an idle window");
    }

    #[test]
    fn passing_over_reports_nothing_and_each_link_is_a_place_of_its_own() {
        let mut h = harness();
        for y in [110, 130, 110, 130] {
            h.pointer_move(10, y);
            h.advance(NEARLY);
        }
        h.pointer_move(200, 50);
        h.advance(REST * 2);
        assert!(h.messages().is_empty());
        // "one  two" in the fixed font: 7 px per character.
        h.pointer_move(5, 150);
        h.advance(REST);
        h.ui.show_tip("1");
        assert_eq!(h.ui.tip().unwrap().1.x, 8, "at the window's margin");
        h.pointer_move(5 * 7 + 5, 150);
        assert_eq!(h.ui.tip(), None);
        h.advance(REST);
        h.ui.show_tip("2");
        assert_eq!(h.ui.tip().unwrap().1.x, 5 * 7, "beside its own link");
        assert_eq!(h.messages(), [Msg::Rest("one"), Msg::Rest("two")]);
        // Between the links there is nothing.
        h.pointer_move(3 * 7 + 5, 150);
        assert!(!h.ui.pointer_rests());
    }

    #[test]
    fn words_that_come_when_the_pointer_has_left_are_not_shown() {
        let mut h = harness();
        h.pointer_move(10, 110);
        h.advance(REST);
        h.pointer_move(200, 20);
        h.ui.show_tip("late");
        assert_eq!(h.ui.tip(), None);
    }

    #[test]
    fn leaving_a_click_a_key_the_wheel_and_a_layer_take_it_away() {
        type Way = (&'static str, fn(&mut Harness<Msg>));
        let ways: [Way; 9] = [
            ("elsewhere", |h| h.pointer_move(200, 20)),
            ("the next block", |h| h.pointer_move(10, 130)),
            ("press", |h| h.press(10, 110)),
            ("right press", |h| h.press_with(10, 110, PointerButton::Right, Mods::NONE, 1)),
            ("key", |h| {
                h.key(Key::Char('x'), Mods::NONE);
            }),
            ("wheel", |h| {
                h.wheel(10, 110, 30.0);
            }),
            ("out of the window", |h| {
                h.ui.handle(&Event::PointerLeave);
            }),
            ("another window", |h| {
                h.ui.handle(&Event::Focus(false));
            }),
            ("a layer", |h| {
                h.ui.open_layer(LayerKind::Menu, Anchor::Center, Box::new(Label::new("menu")));
            }),
        ];
        for (name, way) in ways {
            let mut h = shown();
            let clean = {
                let mut h = harness();
                h.pointer_move(10, 110);
                h.render().to_vec()
            };
            h.paint_damage();
            assert_ne!(h.pixels(), &clean[..], "it is painted");
            way(&mut h);
            assert_eq!((h.ui.tip(), h.ui.pointer_rests()), (None, false), "{name}");
            h.paint_damage();
            if name == "key" || name == "wheel" {
                assert!(h.pixels() == &clean[..], "{name}: pixels of the box remained");
            }
        }
    }

    #[test]
    fn once_dismissed_it_stays_away_until_the_pointer_has_been_elsewhere() {
        let mut h = shown();
        h.key(Key::Char('x'), Mods::NONE);
        h.pointer_move(12, 111);
        h.ui.request_layout();
        h.render();
        h.advance(REST * 3);
        assert!(h.messages().is_empty());
        h.pointer_move(200, 20);
        h.pointer_move(10, 110);
        h.advance(REST);
        assert_eq!(h.messages(), [Msg::Rest("a")]);
    }

    #[test]
    fn it_takes_no_click_from_what_is_under_it() {
        let mut h = harness();
        h.pointer_move(10, 130);
        h.advance(REST);
        h.ui.show_tip("covers the first block");
        let rect = h.ui.tip().unwrap().1;
        let (x, y) = (rect.x + 5, rect.y + rect.h / 2);
        assert!((100..120).contains(&y), "over the first block: {rect:?}");
        h.messages();
        h.click(x, y);
        assert_eq!(h.messages(), [Msg::Click("a")]);
        // And its own block keeps its click while the box is there.
        let mut h = shown();
        h.click(10, 110);
        assert_eq!(h.messages(), [Msg::Click("a")]);
    }

    #[test]
    fn a_new_layout_asks_again_about_what_is_under_the_pointer_now() {
        let mut h = shown();
        h.ui.set_theme(h.ui.theme().clone().with_scale(1.1));
        h.render();
        assert_eq!(h.ui.tip(), None, "the box would be about something that moved");
        h.advance(REST);
        assert_eq!(h.messages(), [Msg::Rest("a")]);
        // The second block is under the pointer now, which has not moved.
        h.ui.set_theme(h.ui.theme().clone().with_scale(0.9));
        h.render();
        h.advance(REST);
        assert_eq!(h.messages(), [Msg::Rest("b")]);
        assert!(h.ui.next_deadline().is_none());
    }

    #[test]
    fn nothing_under_a_layer_is_rested_on() {
        for kind in [LayerKind::Menu, LayerKind::Modal] {
            let mut h = harness();
            h.ui.open_layer(kind, Anchor::Center, Box::new(Label::new("above")));
            h.render();
            h.pointer_move(10, 110);
            h.advance(REST * 2);
            assert!(h.messages().is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn the_box_is_above_and_stays_inside_the_window() {
        let (size, window) = (Size::new(100, 30), Size::new(400, 300));
        let at = |zone: Rect| {
            let p = origin(zone, size, window, 4, 8);
            (p.x, p.y)
        };
        assert_eq!(at(Rect::new(50, 100, 20, 10)), (50, 66));
        assert_eq!(at(Rect::new(50, 5, 20, 10)), (50, 19), "no room above");
        assert_eq!(at(Rect::new(380, 100, 20, 10)), (292, 66), "right edge");
        assert_eq!(at(Rect::new(-10, 100, 20, 10)), (8, 66), "left edge");
        // Higher than the window: from its top.
        let tall = origin(Rect::new(50, 280, 20, 10), Size::new(100, 290), window, 4, 8);
        assert_eq!((tall.x, tall.y), (50, 8));

        let mut h = shown();
        h.ui.show_tip(&"many words ".repeat(200));
        let rect = h.ui.tip().unwrap().1;
        assert!(rect.x >= 8 && rect.y >= 8 && rect.right() <= 392 && rect.bottom() <= 292, "{rect:?}");
    }
}
