//! Whole-tree behaviour through the public interface only, as an
//! application sees it: a virtual list inside real layout, and the rule
//! that painting only the damaged area gives the same picture as
//! painting everything.

use caute_ui::draw::{Color, Rect};
use caute_ui::{
    column, row, Avatar, Badge, Button, Checkbox, Harness, Id, Key, Label, Menu, Mods, Paint, Panel, Pressable,
    RichSpan, RichText, RowAlign, Split, TextInput, VirtualList, Widget, WidgetExt,
};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Row(usize),
    Send(String),
    Scrolled(bool),
    Nothing,
}

const LIST: Id = Id::named(1);
const INPUT: Id = Id::named(2);

/// Each row is a block of its own colour, so a pixel tells which row
/// is where.
fn color_of(row: usize) -> Color {
    Color::hex(0x20_0000 + (row as u32 + 1) * 0x0503)
}

fn height_of(row: usize) -> i32 {
    20 + 10 * (row % 3) as i32
}

fn block(row: usize) -> Box<dyn Widget<Msg>> {
    Panel::empty().height(height_of(row) as f32).background(Paint::Custom(color_of(row))).boxed()
}

/// A 200 x 100 window holding only a chat-style list of `len` blocks.
fn blocks(len: usize) -> Harness<Msg> {
    let rows = VirtualList::new(len, block).chat().on_scroll(|_, bottom| Some(Msg::Scrolled(bottom))).with_id(LIST);
    let mut h = Harness::new(rows, 200, 100);
    h.render();
    h
}

/// The row drawn at height `y`, found by its colour.
fn row_at(h: &Harness<Msg>, y: i32, len: usize) -> Option<usize> {
    let pixel = h.pixel(5, y);
    (0..len).find(|row| color_of(*row).to_pixel() == pixel)
}

/// Where the top edge of `row` is on screen.
fn top_of(h: &Harness<Msg>, row: usize) -> Option<i32> {
    let pixel = color_of(row).to_pixel();
    (0..100).find(|y| h.pixel(5, *y) == pixel)
}

fn list<R>(h: &mut Harness<Msg>, f: impl FnOnce(&mut VirtualList<Msg>) -> R) -> R {
    h.ui.with::<VirtualList<Msg>, _>(LIST, f).expect("the list")
}

#[test]
fn a_chat_list_starts_at_the_bottom_and_follows_new_rows() {
    let mut h = blocks(1000);
    assert_eq!(row_at(&h, 99, 1000), Some(999));
    assert!(list(&mut h, |l| l.is_at_bottom()));
    // Few of a thousand rows were ever built.
    let visible = list(&mut h, |l| l.visible_rows());
    assert!(visible.end == 1000 && visible.len() <= 6, "{visible:?}");

    list(&mut h, |l| l.append(3));
    h.render();
    assert_eq!(row_at(&h, 99, 1003), Some(1002), "still at the bottom");
    assert_eq!(top_of(&h, 1002), Some(100 - height_of(1002)));
}

#[test]
fn rows_arriving_while_scrolled_up_do_not_move_the_view() {
    let mut h = blocks(1000);
    assert!(h.wheel(100, 50, -300.0));
    h.render();
    assert_eq!(h.messages(), [Msg::Scrolled(false)]);
    let first = row_at(&h, 0, 1000).expect("a row at the top");
    let below = row_at(&h, 60, 1000).expect("a row lower down");
    let (first_top, below_top) = (top_of(&h, first), top_of(&h, below));
    assert!(first < 995);

    list(&mut h, |l| l.append(5));
    h.render();
    assert_eq!((top_of(&h, first), top_of(&h, below)), (first_top, below_top), "appending");
    assert!(!list(&mut h, |l| l.is_at_bottom()));

    // Older rows loaded above: the application's row numbers shift by
    // 50, which this builder does not model, so compare positions only.
    let before: Vec<u32> = (0..100).map(|y| h.pixel(5, y)).collect();
    list(&mut h, |l| l.prepend(50));
    h.render();
    // The widgets kept for the rows in view moved with their rows.
    let after: Vec<u32> = (0..100).map(|y| h.pixel(5, y)).collect();
    assert_eq!(before, after, "prepending");
    let visible = list(&mut h, |l| l.visible_rows());
    assert_eq!(visible.start, first + 50, "the list follows the rows it showed");

    // Back to the end with the wheel: the list follows again.
    for _ in 0..10 {
        h.wheel(100, 50, 400.0);
    }
    assert!(list(&mut h, |l| l.is_at_bottom()));
    assert_eq!(h.messages().last(), Some(&Msg::Scrolled(true)));
}

#[test]
fn jumping_and_resizing() {
    let mut h = blocks(100_000);
    list(&mut h, |l| l.scroll_to(40_000, RowAlign::Top));
    h.render();
    assert_eq!(top_of(&h, 40_000), Some(0));
    list(&mut h, |l| l.scroll_to(70_001, RowAlign::Bottom));
    h.render();
    assert_eq!(row_at(&h, 99, 100_000), Some(70_001));
    assert_eq!(row_at(&h, 100 - height_of(70_001) - 1, 100_000), Some(70_000));
    list(&mut h, |l| l.scroll_to(5, RowAlign::Center));
    h.render();
    let top = top_of(&h, 5).expect("row 5 in view");
    assert_eq!(top, (100 - height_of(5)) / 2);

    // Scrolled up, a taller or shorter window keeps the top row in place.
    h.resize(200, 160);
    h.render();
    assert_eq!(top_of(&h, 5), Some(top));
    // At the bottom, the last row stays at the bottom edge instead.
    list(&mut h, |l| l.scroll_to_bottom());
    h.render();
    assert_eq!(row_at(&h, 159, 100_000), Some(99_999));
    h.resize(200, 70);
    h.render();
    assert_eq!(row_at(&h, 69, 100_000), Some(99_999));
    h.resize(200, 300);
    h.render();
    assert_eq!(row_at(&h, 299, 100_000), Some(99_999));
}

#[test]
fn a_narrower_window_rewraps_rows_and_keeps_the_place() {
    // FixedFonts: 7 px per character, 20 px per line. 60 characters
    // wrap to more lines as the window narrows.
    let text = |row: usize| format!("{row:04} {}", "word ".repeat(11));
    let build = move |row: usize| Label::new(text(row)).wrap().boxed() as Box<dyn Widget<Msg>>;
    let mut h = Harness::new(VirtualList::new(500, build).chat().with_id(LIST), 440, 200);
    h.render();
    let wide = list_rows(&mut h);
    assert_eq!((wide.end, wide.len()), (500, 10));
    // Stuck to the bottom: after re-wrapping the last row is still last.
    h.resize(150, 200);
    h.render();
    let narrow = list_rows(&mut h);
    assert_eq!(narrow.end, 500);
    assert!(narrow.len() <= 4, "rows are three or four lines tall now: {narrow:?}");

    // Scrolled up: the first visible row stays the first visible row.
    list(&mut h, |l| l.scroll_to(100, RowAlign::Top));
    h.render();
    assert_eq!(list_rows(&mut h).start, 100);
    h.resize(440, 200);
    h.render();
    assert_eq!(list_rows(&mut h).start, 100);
    h.resize(90, 200);
    h.render();
    assert_eq!(list_rows(&mut h).start, 100);
}

fn list_rows(h: &mut Harness<Msg>) -> std::ops::Range<usize> {
    list(h, |l| l.visible_rows())
}

#[test]
fn removing_and_changing_rows() {
    let mut h = blocks(50);
    list(&mut h, |l| l.scroll_to(20, RowAlign::Top));
    h.render();
    // A row above the view goes: the builder's numbering shifts by one,
    // so what was row 20 is now built as 19... the list shows the same
    // place, which is now called 19.
    list(&mut h, |l| l.remove(3));
    h.render();
    assert_eq!(list_rows(&mut h).start, 19);
    list(&mut h, |l| l.invalidate(19));
    h.render();
    assert_eq!(top_of(&h, 19), Some(0), "rebuilt under its new number");
    list(&mut h, |l| l.reset(4));
    h.render();
    // Four rows are 20 + 30 + 40 + 20 tall: more than fits, bottom shown.
    assert_eq!(row_at(&h, 99, 4), Some(3));
    list(&mut h, |l| l.reset(2));
    h.render();
    // Less than fits: a chat keeps it at the bottom edge.
    assert_eq!(top_of(&h, 0), Some(50));
    assert_eq!(row_at(&h, 99, 2), Some(1));
    assert_eq!(h.pixel(5, 10), 0x00FF_FFFF, "nothing above");
}

/// A small chat window: a list of pressable rows on the left, bubbles
/// and a composer on the right.
fn chat_window() -> Harness<Msg> {
    let chats = VirtualList::new(200, |row| {
        let line = strip![
            Avatar::new(format!("Chat {row}")).size(32.0),
            Label::new(format!("Chat number {row} with a long name")),
            Badge::count(row as u32)
        ];
        Pressable::new(line).on_click(move || Msg::Row(row)).boxed()
    });
    let messages = VirtualList::new(5000, |row| {
        let text = RichText::new(vec![
            RichSpan::new(format!("Message {row} ")),
            RichSpan::new("bold ").bold(),
            RichSpan::new("link").link(row as u32),
            RichSpan::new(" and enough further words to make the bubble wrap onto another line"),
        ])
        .selectable()
        .on_link(|_| Msg::Nothing);
        Panel::new(Panel::new(text).padding(8.0).background(Paint::SurfaceHover).radius(10.0).max_width(300.0))
            .padding(4.0)
            .boxed()
    })
    .chat()
    .with_id(LIST);
    let composer = TextInput::area().submit_on_enter().on_submit(|text| Msg::Send(text.to_owned())).with_id(INPUT);
    let bar = row_of(vec![
        Checkbox::new("Check", false).boxed(),
        Button::new("Send").primary().on_click(|| Msg::Nothing).boxed(),
    ]);
    let right = column().flex(1, messages).child(composer).child(bar);
    Harness::new(Split::new(chats, right, 220.0), 700, 400)
}

fn row_of(children: Vec<Box<dyn Widget<Msg>>>) -> caute_ui::Flex<Msg> {
    let mut flex = row().gap(8.0).padding(6.0);
    for child in children {
        flex.push(child, 0);
    }
    flex
}

/// `strip![a, b, c]`: a padded row of widgets of different types.
macro_rules! strip {
    ($($child:expr),+ $(,)?) => {
        row_of(vec![$($child.boxed()),+])
    };
}
use strip;

/// For steps whose result (was the event used?) does not matter here.
fn done<T>(_result: T) {}

/// Paint the damage as a window would, then everything afresh: both
/// must give the same picture, or something was left unpainted.
#[track_caller]
fn check_damage(h: &mut Harness<Msg>, what: &str) {
    h.paint_damage();
    let partial = h.pixels().to_vec();
    let full = h.render().to_vec();
    if partial != full {
        let width = h.ui.size().w as usize;
        let wrong: Vec<usize> = (0..partial.len()).filter(|i| partial[*i] != full[*i]).collect();
        let (xs, ys) = (wrong.iter().map(|i| i % width), wrong.iter().map(|i| i / width));
        let area = Rect::new(
            xs.clone().min().unwrap_or(0) as i32,
            ys.clone().min().unwrap_or(0) as i32,
            (xs.max().unwrap_or(0) - wrong.iter().map(|i| i % width).min().unwrap_or(0) + 1) as i32,
            (ys.max().unwrap_or(0) - wrong.iter().map(|i| i / width).min().unwrap_or(0) + 1) as i32,
        );
        panic!("after {what}: {} pixels differ from a full repaint, within {area:?}", wrong.len());
    }
}

type Step = Box<dyn Fn(&mut Harness<Msg>)>;

#[test]
fn partial_repaints_match_full_repaints() {
    let mut h = chat_window();
    h.render();
    let steps: Vec<(&str, Step)> = vec![
        ("hovering a chat row", Box::new(|h| h.pointer_move(100, 50))),
        ("hovering another", Box::new(|h| h.pointer_move(100, 120))),
        ("pressing it", Box::new(|h| h.press(100, 120))),
        ("releasing it", Box::new(|h| h.release(100, 120))),
        ("scrolling the chat list", Box::new(|h| done(h.wheel(100, 120, 90.0)))),
        ("hovering the scrollbar", Box::new(|h| h.pointer_move(214, 60))),
        ("dragging the scrollbar", Box::new(|h| {
            h.press(214, 20);
            h.pointer_move(214, 200);
        })),
        ("letting go of it", Box::new(|h| h.release(214, 200))),
        ("moving to the messages", Box::new(|h| h.pointer_move(400, 150))),
        ("scrolling the messages", Box::new(|h| done(h.wheel(400, 150, -250.0)))),
        ("scrolling a fraction", Box::new(|h| done(h.wheel(400, 150, 7.0)))),
        ("selecting text by dragging", Box::new(|h| {
            h.press(260, 100);
            h.pointer_move(420, 140);
        })),
        ("ending the drag", Box::new(|h| h.release(420, 140))),
        ("selecting a word", Box::new(|h| h.double_click(300, 200))),
        ("clicking into the composer", Box::new(|h| h.click(400, 345))),
        ("typing", Box::new(|h| h.type_text("hello wörld"))),
        ("selecting in the composer", Box::new(|h| done(h.key(Key::Left, Mods::CTRL_SHIFT)))),
        ("a blink of the caret", Box::new(|h| h.advance(std::time::Duration::from_millis(600)))),
        ("a new line", Box::new(|h| done(h.key(Key::Enter, Mods::SHIFT)))),
        ("tabbing to the checkbox", Box::new(|h| done(h.key(Key::Tab, Mods::NONE)))),
        ("checking it", Box::new(|h| done(h.key(Key::Char(' '), Mods::NONE)))),
        ("tabbing to the button", Box::new(|h| done(h.key(Key::Tab, Mods::NONE)))),
        ("tabbing on", Box::new(|h| done(h.key(Key::Tab, Mods::NONE)))),
        ("hovering the button", Box::new(|h| h.pointer_move(330, 380))),
        ("pressing the button", Box::new(|h| h.press(330, 380))),
        ("dragging off the button", Box::new(|h| h.pointer_move(500, 300))),
        ("releasing outside", Box::new(|h| h.release(500, 300))),
        ("grabbing the divider", Box::new(|h| h.press(221, 200))),
        ("dragging the divider", Box::new(|h| h.pointer_move(300, 200))),
        ("dropping the divider", Box::new(|h| h.release(300, 200))),
        ("opening a menu", Box::new(|h| {
            h.ui.show_menu(Menu::new().item("One", || Msg::Nothing).item("Two", || Msg::Nothing), caute_ui::draw::Point::new(350, 100));
        })),
        ("moving in the menu", Box::new(|h| h.pointer_move(370, 150))),
        ("a key in the menu", Box::new(|h| done(h.key(Key::Down, Mods::NONE)))),
        ("closing the menu by a click outside", Box::new(|h| h.click(600, 30))),
        ("a notice", Box::new(|h| done(h.ui.show_notice("Saved", std::time::Duration::from_secs(1))))),
        ("the notice going away", Box::new(|h| h.advance(std::time::Duration::from_secs(2)))),
        ("the pointer leaving the window", Box::new(|h| done(h.ui.handle(&caute_ui::Event::PointerLeave)))),
        ("the window losing the focus", Box::new(|h| done(h.ui.handle(&caute_ui::Event::Focus(false))))),
        ("the window gaining the focus", Box::new(|h| done(h.ui.handle(&caute_ui::Event::Focus(true))))),
    ];
    for (what, step) in &steps {
        step(&mut h);
        check_damage(&mut h, what);
    }
}

#[test]
fn nothing_is_drawn_outside_a_list_or_a_panel() {
    // Rows much wider and taller than the list, inside a small box in
    // the middle of the window.
    let rows = VirtualList::new(50, |row| {
        Panel::new(Label::new(format!("{row} {}", "W".repeat(200))).size(40.0))
            .background(Paint::Accent)
            .min_width(900.0)
            .min_height(90.0)
            .boxed()
    });
    let boxed = Panel::new(rows).width(120.0).height(70.0);
    let root: Panel<Msg> = Panel::new(boxed).align(caute_ui::Place::Center, caute_ui::Place::Center);
    let mut h = Harness::new(root, 300, 200);
    h.render();
    h.wheel(150, 100, 35.0);
    h.render();
    let inside = Rect::new(90, 65, 120, 70);
    let mut painted_inside = 0;
    for y in 0..200 {
        for x in 0..300 {
            let is_background = h.pixel(x, y) == 0x00FF_FFFF;
            if inside.contains(caute_ui::draw::Point::new(x, y)) {
                painted_inside += usize::from(!is_background);
            } else {
                assert!(is_background, "pixel ({x}, {y}) outside the list was painted");
            }
        }
    }
    assert!(painted_inside > 1000);
}

fn rect_of(h: &mut Harness<Msg>, id: Id) -> Rect {
    h.render();
    h.ui.with::<Panel<Msg>, _>(id, |panel| panel.base().rect).expect("a panel with this id")
}

#[test]
fn rows_columns_stacks_and_scroll_areas_place_their_children() {
    use caute_ui::{CrossAlign, MainAlign, Place, ScrollArea, Stack};
    let ids: Vec<Id> = (10..20).map(Id::named).collect();
    let fixed = |id: Id, w: f32, h: f32| Panel::<Msg>::empty().width(w).height(h).with_id(id);

    // A row: two fixed children, two flexible ones sharing 1 : 3.
    let line = row()
        .gap(10.0)
        .padding(5.0)
        .child(fixed(ids[0], 40.0, 20.0))
        .flex(1, Panel::<Msg>::empty().with_id(ids[1]))
        .flex(3, Panel::<Msg>::empty().height(30.0).with_id(ids[2]))
        .child(fixed(ids[3], 50.0, 10.0));
    let mut h = Harness::new(Panel::new(line).align(Place::Fill, Place::Start), 400, 300);
    // 400 - 2*5 padding - 3*10 gaps - 90 fixed = 270 to share.
    assert_eq!(rect_of(&mut h, ids[0]), Rect::new(5, 10, 40, 20), "centred across a 30 px row");
    assert_eq!(rect_of(&mut h, ids[1]), Rect::new(55, 20, 67, 0));
    assert_eq!(rect_of(&mut h, ids[2]), Rect::new(132, 5, 203, 30));
    assert_eq!(rect_of(&mut h, ids[3]), Rect::new(345, 15, 50, 10));

    // A column stretches its children; alignment and spreading.
    let stacked = column()
        .main_align(MainAlign::SpaceBetween)
        .child(fixed(ids[0], 40.0, 20.0))
        .child_aligned(CrossAlign::End, fixed(ids[1], 40.0, 20.0))
        .child_aligned(CrossAlign::Center, fixed(ids[2], 40.0, 20.0));
    let mut h = Harness::new(stacked, 200, 100);
    assert_eq!(rect_of(&mut h, ids[0]), Rect::new(0, 0, 200, 20), "stretching wins over a child's own width");
    assert_eq!(rect_of(&mut h, ids[1]), Rect::new(160, 40, 40, 20));
    assert_eq!(rect_of(&mut h, ids[2]), Rect::new(80, 80, 40, 20));

    // A stack: one child fills it, another sits in a corner.
    let stack = Stack::new()
        .child(Panel::<Msg>::empty().with_id(ids[0]))
        .placed(Place::End, Place::End, fixed(ids[1], 30.0, 30.0));
    let mut h = Harness::new(stack, 200, 100);
    assert_eq!(rect_of(&mut h, ids[0]), Rect::new(0, 0, 200, 100));
    assert_eq!(rect_of(&mut h, ids[1]), Rect::new(170, 70, 30, 30));

    // Everything scales with the theme.
    h.ui.set_theme(caute_ui::draw::Theme::light().with_scale(2.0));
    assert_eq!(rect_of(&mut h, ids[1]), Rect::new(140, 40, 60, 60));

    // A scroll area moves its content and stops at both ends.
    let mut tall = column();
    for id in &ids[..5] {
        tall.push(fixed(*id, 50.0, 100.0).boxed(), 0);
    }
    let mut h = Harness::new(ScrollArea::new(tall), 200, 150);
    assert_eq!(rect_of(&mut h, ids[1]).y, 100);
    assert!(h.wheel(50, 50, 120.0));
    assert_eq!(rect_of(&mut h, ids[1]).y, -20);
    h.wheel(50, 50, 9999.0);
    assert_eq!(rect_of(&mut h, ids[4]).bottom(), 150);
    assert!(!h.wheel(50, 50, 10.0), "at the end the wheel is left to whatever is outside");
    h.wheel(50, 50, -9999.0);
    assert_eq!(rect_of(&mut h, ids[0]).y, 0);
}

/// What a ticking widget holds stays clickable, and a text is found where
/// it is drawn, also inside a button.
#[test]
fn a_ticker_passes_clicks_on_and_text_is_found_where_it_is_shown() {
    let words = RichText::<Msg>::new(vec![RichSpan::new("keys "), RichSpan::new("std").bold()]);
    let line = row::<Msg>()
        .child(Pressable::new(words).on_click(|| Msg::Row(7)))
        .child(Label::new("12:30"))
        .child(Button::new("[send ↵]").on_click(|| Msg::Send("x".into())));
    let mut h = Harness::new(caute_ui::Ticker::new(line.boxed(), Msg::Nothing), 400, 60);
    h.render();
    let std = h.ui.find_text("std").expect("the word is found");
    let keys = h.ui.find_text("keys").expect("found");
    assert!(std.x > keys.x, "where it is in the line");
    assert!(h.ui.find_text("12:30").is_some() && h.ui.find_text("nowhere").is_none());
    h.click(std.x + 2, std.y + 2);
    assert_eq!(h.messages(), vec![Msg::Row(7)]);
    let send = h.ui.find_text("send").expect("a button's words");
    h.click(send.x + send.w / 2, send.y + send.h / 2);
    assert_eq!(h.messages(), vec![Msg::Send("x".into())]);
}
