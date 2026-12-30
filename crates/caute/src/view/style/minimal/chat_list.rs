//! The chat list pane: the title row (`chats 6`, then `[+ new]` and
//! `menu`), the filters as a line of words (`all unread groups contacts
//! notes`, the active one underlined), numbered rows of two lines
//! (`2ch index | prefix+name | 3ch unread | 4ch age`, then the dim
//! preview under the name), the search field at the bottom (`/ find`),
//! and the legend of the prefixes.
//!
//! It draws `ChatRow`s and emits `Msg`s; the number, prefix, age and
//! counts come worded from the presentation layer.

use std::cell::RefCell;
use std::rc::Rc;

use caute_presentation::chat_list::{ChatRow, FilterChip, RowMark};
use caute_presentation::keymode::ActionWords;
use caute_presentation::Intent;
use caute_ui::draw::{Align, Size};
use caute_ui::{
    column, spacer, Base, Constraints, Label, LayoutCx, Paint, PaintCx, Panel, Place, Pressable, RichSpan,
    RichText, Separator, Slot, Stack, TextInput, VirtualList, Widget, WidgetExt,
};

use super::grid::{Bleed, Col, Grid};
use crate::msg::{FieldId, Msg, CHAT_CHIPS, CHAT_EMPTY, CHAT_LIST, LIST_SEARCH};
use crate::view::W;
use crate::widgets::Watch;

/// The list is this many cells wide in the design.
pub const WIDTH_CELLS: f32 = 38.0;
/// The cell of 14 px monospace (DejaVu Sans Mono, Noto Sans Mono: 0.602
/// em), in logical pixels: what the pane's width is set from, since
/// `Panes` takes logical pixels and not cells.
pub const CELL_ESTIMATE: f32 = 14.0 * 0.602;
/// Hints, previews, filters and the legend.
pub const SMALL: f32 = 12.5;

/// The padding a bare text field keeps inside itself (the toolkit's
/// `TextInput` padding), pulled back onto the grid by `Bleed`.
pub const FIELD_PAD: (f32, f32) = (10.0, 7.0);

/// A dim word that does something when clicked.
pub fn action(word: &str, msg: Msg) -> Pressable<Msg> {
    Pressable::new(Label::new(word).muted()).no_highlight().on_click(move || msg.clone())
}

/// One chat: marker, index, prefix and name, unread, age; under the
/// name, the last message.
pub fn chat_row(chat: &ChatRow) -> W {
    // A chat waiting for the user's answer stands out by weight: the
    // accent is kept for unread messages, files to fetch and sending.
    let name = Label::new(&chat.title);
    let name = match chat.mark {
        RowMark::Normal => name,
        RowMark::NeedsAnswer => name.bold(),
        RowMark::Pending => name.muted(),
    };
    let mut name_col = Grid::new().gap(0).col(Col::Cells(1), Label::new(chat.prefix.to_string()).muted());
    // The name is cut on a cell with an ellipsis (a label does not wrap).
    name_col = name_col.col(Col::Fill(None), if chat.open { name.bold() } else { name });
    if chat.reports > 0 {
        // Reports wait for the user as a moderator.
        name_col = name_col.col(Col::Fit, Label::new(format!(" !{}", chat.reports)).bold().color(Paint::Danger));
    }
    let unread = if chat.unread > 0 {
        format!("+{}", chat.unread)
    } else if chat.mention {
        "@".to_owned()
    } else if chat.attention {
        "+".to_owned()
    } else {
        String::new()
    };
    let unread_paint = if chat.muted { Paint::Muted } else { Paint::Accent };
    let first = Grid::new()
        .sides(2, 2)
        .col(Col::Cells(2), Label::new(chat.number.to_string()).muted())
        .col(Col::Fill(None), name_col)
        .col_end(Col::Cells(3), Label::new(unread).bold().color(unread_paint))
        .col_end(Col::Cells(4), Label::new(&chat.age).muted());
    let preview = Label::new(chat.preview_line()).size(SMALL).muted();
    let preview = if chat.event { preview.italic() } else { preview };
    let second = Grid::new().sides(2, 2).blank(2).col(Col::Fill(None), preview);
    let mut grid = Grid::new().pad(4.0, 4.0).col(Col::Fill(None), column::<Msg>().child(first).child(second));
    if chat.open {
        grid = grid.background(Paint::Band).marker(0, Paint::Accent);
    } else if chat.selected {
        grid = grid.background(Paint::Band).marker(0, Paint::Muted);
    }
    let id = chat.chat;
    Pressable::new(grid)
        .no_highlight()
        .on_click(move || Msg::ChatClicked(id))
        .on_context(move |at| Msg::ChatMenu(id, at))
        .boxed()
}

/// The filters as one or more lines of short words: the active one in the
/// text colour, bold and underlined, the others dim. `width`: the pane's
/// width in logical pixels (never more than the list's 38 cells here).
pub fn chips(words: &[FilterChip], width: f32) -> W {
    if words.is_empty() {
        return spacer::<Msg>().boxed();
    }
    let cells = (width / CELL_ESTIMATE).floor().min(WIDTH_CELLS) as usize;
    let new_line = || Grid::new().sides(2, 2).gap(1).pad(3.0, 3.0);
    let mut lines = column::<Msg>();
    let mut line = new_line();
    let mut used = 4;
    for chip in words {
        // Small text takes about 0.9 of a cell per character.
        let wide = (chip.label.chars().count() * 9).div_ceil(10) + 1;
        if used > 4 && used + wide > cells {
            lines = lines.child(std::mem::replace(&mut line, new_line()));
            used = 4;
        }
        used += wide;
        let span = RichSpan::new(chip.label.clone()).size(SMALL / 14.0);
        let span = if chip.active { span.bold().underline() } else { span.color(Paint::Muted) };
        let label = RichText::<Msg>::new(vec![span]).max_lines(1);
        let intent = chip.intent.clone();
        line = line.col(Col::Fit, Pressable::new(label).no_highlight().on_click(move || Msg::Do(intent.clone())));
    }
    lines.child(line).child(Separator::horizontal()).boxed()
}

/// What is said where the rows would be when there are none.
pub fn empty(text: &str) -> W {
    if text.is_empty() {
        return spacer::<Msg>().boxed();
    }
    Panel::new(Label::new(text).wrap().muted().align(Align::Center)).padding(16.0).boxed()
}

/// The number of chats beside the title, read from the rows at layout.
struct Count {
    base: Base,
    rows: Rc<RefCell<Vec<ChatRow>>>,
    label: Label,
}

impl Count {
    fn new(rows: &Rc<RefCell<Vec<ChatRow>>>) -> Self {
        Self { base: Base::default(), rows: Rc::clone(rows), label: Label::new("").muted() }
    }
}

impl std::fmt::Debug for Count {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Count").finish_non_exhaustive()
    }
}

impl Widget<Msg> for Count {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let count = self.rows.borrow().len().to_string();
        if self.label.text() != count {
            self.label.set_text(count);
        }
        let size = caute_ui::measure::<Msg>(&mut self.label, cx, bc);
        caute_ui::place::<Msg>(&mut self.label, 0, 0);
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        cx.child::<Msg>(&mut self.label);
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<Msg>)) {
        f(&mut self.label);
    }
}

/// The pane: built once (again for another key mode), then changed
/// through the ids of its parts.
pub fn pane(rows: &Rc<RefCell<Vec<ChatRow>>>, words: ActionWords) -> W {
    let for_list = Rc::clone(rows);
    let list = VirtualList::new(rows.borrow().len(), move |index| match for_list.borrow().get(index) {
        Some(chat) => chat_row(chat),
        None => spacer::<Msg>().boxed(),
    })
    .with_id(CHAT_LIST);
    let title = Grid::new()
        .sides(2, 2)
        .gap(1)
        .pad(6.0, 6.0)
        .col(Col::Fit, Label::new("chats").bold())
        .col(Col::Fit, Count::new(rows))
        .col(Col::Fill(None), spacer::<Msg>())
        .col(Col::Fit, action(&words.new_chat(), Msg::Do(Intent::ShowNewChat)))
        .col(Col::Fit, action("menu", Msg::Do(Intent::ShowMainMenu)));
    let search = TextInput::field().bare().placeholder("/ find").on_change(|_| Msg::Text(FieldId::ListSearch)).with_id(LIST_SEARCH);
    let search = Grid::new().sides(2, 2).pad(2.0, 2.0).col(
        Col::Fill(None),
        Bleed::new(Watch::new(search, || Msg::FieldPressed(FieldId::ListSearch)), FIELD_PAD.0, FIELD_PAD.1),
    );
    let legend = Grid::new()
        .sides(2, 2)
        .gap(2)
        .pad(6.0, 6.0)
        .col(Col::Fit, legend_word('#', "group"))
        .col(Col::Fit, legend_word('@', "contact"))
        .col(Col::Fit, legend_word('*', "notes"));
    let body = Stack::new().child(Panel::new(list).padding((0.0, 4.0))).placed(
        Place::Center,
        Place::Center,
        Slot::new(spacer::<Msg>()).with_id(CHAT_EMPTY),
    );
    column()
        .child(title)
        .child(Separator::horizontal())
        .child(Slot::new(spacer::<Msg>()).with_id(CHAT_CHIPS))
        .flex(1, body)
        .child(search)
        .child(Separator::horizontal())
        .child(legend)
        .boxed()
}

fn legend_word(prefix: char, word: &str) -> Label {
    Label::new(format!("{prefix} {word}")).size(SMALL).muted()
}
