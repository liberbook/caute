//! A file browser inside the window, for opening and saving: there is no
//! native dialog to call without pulling in a desktop toolkit.
//!
//! Show it with [`crate::Ui::show_dialog`]. It lists one directory at a
//! time (folders first), narrows the list as the user types, has a path
//! field for typing or pasting a location, and a switch for hidden files.

use std::path::{Path, PathBuf};

use caute_draw::{Point, Rect, Size};

use crate::controls::{ui_style, Button, Checkbox, Line};
use crate::core::{
    measure, place, route_to_children, Base, Constraints, Cursor, Event, EventCx, Key, LayoutCx, PaintCx,
    PointerButton, Widget,
};
use crate::edit::TextInput;
use crate::icons::Icon;
use crate::scroll::{ScrollMetrics, Scrollbar};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChooserMode {
    /// Pick an existing file.
    Open,
    /// Pick a folder and a name for a new file.
    Save,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    is_dir: bool,
    size: u64,
}

/// The entries of a directory, folders first, each group by name without
/// regard to case. Unreadable directories give an empty list.
fn read_entries(dir: &Path, show_hidden: bool) -> Vec<Entry> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = listing
        .filter_map(Result::ok)
        .filter_map(|item| {
            let name = item.file_name().to_string_lossy().into_owned();
            if !show_hidden && name.starts_with('.') {
                return None;
            }
            // Follows symbolic links, so a link to a folder opens as one.
            let meta = std::fs::metadata(item.path()).ok();
            Some(Entry {
                is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
                size: meta.as_ref().map_or(0, |m| m.len()),
                name,
            })
        })
        .collect();
    entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase(), entry.name.clone()));
    entries
}

/// Indices of the entries whose names contain `filter`, ignoring case.
fn filter_entries(entries: &[Entry], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    (0..entries.len()).filter(|&i| needle.is_empty() || entries[i].name.to_lowercase().contains(&needle)).collect()
}

/// A file size for people: "532 B", "1.4 MB".
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

type Chosen<M> = Box<dyn Fn(PathBuf) -> M>;
type Cancelled<M> = Box<dyn Fn() -> M>;

pub struct FileChooser<M> {
    base: Base,
    mode: ChooserMode,
    title: String,
    dir: PathBuf,
    entries: Vec<Entry>,
    /// Indices into `entries` that pass the filter.
    shown: Vec<usize>,
    /// Index into `shown`.
    selected: Option<usize>,
    scroll: i32,
    /// The list's box, relative to the chooser's corner.
    list_rel: Rect,
    bar: Scrollbar,
    hovered: Option<usize>,
    up: Button<M>,
    path: TextInput<M>,
    /// Open: narrows the list. Save: the file's name.
    name: TextInput<M>,
    hidden: Checkbox<M>,
    cancel: Button<M>,
    accept: Button<M>,
    /// What the fields held when last looked at, to notice edits.
    seen_name: String,
    seen_hidden: bool,
    on_choose: Chosen<M>,
    on_cancel: Option<Cancelled<M>>,
    /// Told the folder each time it changes, so the application can
    /// start there next time.
    on_dir: Option<Chosen<M>>,
}

impl<M> std::fmt::Debug for FileChooser<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileChooser")
            .field("mode", &self.mode)
            .field("dir", &self.dir)
            .field("entries", &self.entries.len())
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

const ROW_HEIGHT: f32 = 30.0;
const PAD: f32 = 16.0;

impl<M: 'static> FileChooser<M> {
    /// A chooser for an existing file, starting in `dir`.
    pub fn open(dir: impl Into<PathBuf>, on_choose: impl Fn(PathBuf) -> M + 'static) -> Self {
        Self::new(ChooserMode::Open, dir.into(), "", Box::new(on_choose))
    }

    /// A chooser for where to save, with a suggested file name.
    pub fn save(dir: impl Into<PathBuf>, name: &str, on_choose: impl Fn(PathBuf) -> M + 'static) -> Self {
        Self::new(ChooserMode::Save, dir.into(), name, Box::new(on_choose))
    }

    fn new(mode: ChooserMode, dir: PathBuf, name: &str, on_choose: Chosen<M>) -> Self {
        let (title, accept, placeholder) = match mode {
            ChooserMode::Open => ("Open file", "Open", "Type to filter"),
            ChooserMode::Save => ("Save file", "Save", "File name"),
        };
        let mut chooser = Self {
            base: Base::default(),
            mode,
            title: title.to_owned(),
            dir: PathBuf::new(),
            entries: Vec::new(),
            shown: Vec::new(),
            selected: None,
            scroll: 0,
            list_rel: Rect::ZERO,
            bar: Scrollbar::default(),
            hovered: None,
            up: Button::icon(Icon::ChevronUp),
            path: TextInput::field(),
            name: TextInput::field().placeholder(placeholder).text_value(name),
            hidden: Checkbox::new("Hidden files", false),
            cancel: Button::new("Cancel"),
            accept: Button::new(accept).primary(),
            seen_name: name.to_owned(),
            seen_hidden: false,
            on_choose,
            on_cancel: None,
            on_dir: None,
        };
        chooser.load(dir);
        chooser
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn on_cancel(mut self, f: impl Fn() -> M + 'static) -> Self {
        self.on_cancel = Some(Box::new(f));
        self
    }

    /// Called with the folder whenever the user moves to another one.
    pub fn on_dir_change(mut self, f: impl Fn(PathBuf) -> M + 'static) -> Self {
        self.on_dir = Some(Box::new(f));
        self
    }

    pub fn show_hidden(mut self, show: bool) -> Self {
        self.hidden.set_checked(show);
        self.seen_hidden = show;
        self.reload();
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Names in the list as it is shown now.
    pub fn visible_names(&self) -> Vec<&str> {
        self.shown.iter().map(|&i| self.entries[i].name.as_str()).collect()
    }

    fn load(&mut self, dir: PathBuf) {
        // A folder that does not exist (remembered from last time, since
        // removed): the nearest one above that does.
        let mut dir = dir;
        while !dir.is_dir() {
            match dir.parent() {
                Some(parent) => dir = parent.to_path_buf(),
                None => {
                    dir = PathBuf::from("/");
                    break;
                }
            }
        }
        self.dir = dir.canonicalize().unwrap_or(dir);
        self.path.set_text(&self.dir.to_string_lossy());
        if self.mode == ChooserMode::Open {
            self.name.clear();
            self.seen_name.clear();
        }
        self.reload();
    }

    fn reload(&mut self) {
        self.entries = read_entries(&self.dir, self.hidden.is_checked());
        self.refilter();
    }

    fn refilter(&mut self) {
        let filter = if self.mode == ChooserMode::Open { self.name.text() } else { "" };
        self.shown = filter_entries(&self.entries, filter);
        self.selected = (self.mode == ChooserMode::Open && !self.shown.is_empty() && !filter.trim().is_empty())
            .then_some(0);
        self.scroll = 0;
        self.hovered = None;
    }

    fn enter(&mut self, cx: &mut EventCx<'_, M>, dir: PathBuf) {
        self.load(dir);
        if let Some(on_dir) = &self.on_dir {
            cx.emit(on_dir(self.dir.clone()));
        }
        cx.request_layout();
    }

    /// The list's box in the window.
    fn list(&self) -> Rect {
        self.list_rel.translate(self.base.rect.x, self.base.rect.y)
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.selected.and_then(|i| self.shown.get(i)).map(|&i| &self.entries[i])
    }

    fn choose(&mut self, cx: &mut EventCx<'_, M>, path: PathBuf) {
        cx.emit((self.on_choose)(path));
        cx.close_layer();
    }

    fn cancel(&mut self, cx: &mut EventCx<'_, M>) {
        if let Some(on_cancel) = &self.on_cancel {
            cx.emit(on_cancel());
        }
        cx.close_layer();
    }

    /// The Open / Save button, Enter, or a double click.
    fn accept(&mut self, cx: &mut EventCx<'_, M>) {
        if let Some(entry) = self.selected_entry() {
            let path = self.dir.join(&entry.name);
            if entry.is_dir {
                self.enter(cx, path);
                return;
            }
            if self.mode == ChooserMode::Open {
                self.choose(cx, path);
                return;
            }
        }
        if self.mode == ChooserMode::Save {
            let name = self.name.text().trim().to_owned();
            // A name is a name: no way out of the folder shown.
            if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                return;
            }
            let path = self.dir.join(&name);
            if path.is_dir() {
                self.enter(cx, path);
            } else {
                self.choose(cx, path);
            }
        }
    }

    /// Enter in the path field: go there, or take it if it is a file.
    fn accept_path(&mut self, cx: &mut EventCx<'_, M>) {
        let typed = self.path.text().trim();
        let path = match typed.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map_or_else(|| PathBuf::from(typed), |home| PathBuf::from(home).join(rest)),
            None => PathBuf::from(typed),
        };
        if path.is_dir() {
            self.enter(cx, path);
        } else if path.is_file() && self.mode == ChooserMode::Open {
            self.choose(cx, path);
        } else if let (ChooserMode::Save, Some(parent), Some(name)) = (self.mode, path.parent(), path.file_name()) {
            if parent.is_dir() {
                let name = name.to_string_lossy().into_owned();
                self.enter(cx, parent.to_path_buf());
                self.name.set_text(&name);
                self.seen_name = name;
            }
        }
    }

    fn select(&mut self, cx: &mut EventCx<'_, M>, index: Option<usize>) {
        self.selected = index.filter(|&i| i < self.shown.len());
        if let (ChooserMode::Save, Some(entry)) = (self.mode, self.selected_entry()) {
            if !entry.is_dir {
                let name = entry.name.clone();
                self.name.set_text(&name);
                self.seen_name = name;
            }
        }
        // Keep the selection in view.
        if let Some(index) = self.selected {
            let row = cx.theme.px(ROW_HEIGHT);
            let top = index as i32 * row;
            self.scroll = self.scroll.min(top).max(top + row - self.list().h);
        }
        self.clamp_scroll(cx.theme.px(ROW_HEIGHT));
        cx.request_paint(self.base.rect);
    }

    fn clamp_scroll(&mut self, row: i32) {
        let content = self.shown.len() as i32 * row;
        self.scroll = self.scroll.clamp(0, (content - self.list().h).max(0));
    }

    fn metrics(&self, row: i32) -> ScrollMetrics {
        ScrollMetrics {
            content: self.shown.len() as i64 * i64::from(row),
            viewport: i64::from(self.list().h),
            offset: i64::from(self.scroll),
        }
    }

    fn row_at(&self, pos: Point, row: i32) -> Option<usize> {
        if !self.list().contains(pos) || pos.x >= self.list().right() - row / 2 {
            return None;
        }
        let index = ((pos.y - self.list().y + self.scroll) / row.max(1)) as usize;
        (index < self.shown.len()).then_some(index)
    }

    /// Act on what the parts did during the event just routed to them.
    fn after_children(&mut self, cx: &mut EventCx<'_, M>) {
        if self.up.take_clicked() {
            if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
                self.enter(cx, parent);
            }
        }
        if self.cancel.take_clicked() {
            self.cancel(cx);
        }
        if self.accept.take_clicked() {
            self.accept(cx);
        }
        if self.hidden.is_checked() != self.seen_hidden {
            self.seen_hidden = self.hidden.is_checked();
            self.reload();
            cx.request_paint(self.base.rect);
        }
        if self.name.text() != self.seen_name {
            self.seen_name = self.name.text().to_owned();
            if self.mode == ChooserMode::Open {
                self.refilter();
            } else {
                self.selected = None;
            }
            cx.request_paint(self.base.rect);
        }
    }
}

impl<M: 'static> Widget<M> for FileChooser<M> {
    fn base(&self) -> &Base {
        &self.base
    }

    fn base_mut(&mut self) -> &mut Base {
        &mut self.base
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, bc: Constraints) -> Size {
        let theme = cx.theme;
        let size = Size::new(theme.px(640.0).min(bc.max.w), theme.px(480.0).min(bc.max.h));
        let (pad, gap) = (theme.px(PAD), theme.px(10.0));
        let inner_w = (size.w - 2 * pad).max(0);
        let title = Line::new(cx.fonts.metrics(), cx.theme, &self.title, ui_style(theme).bold(), inner_w as f32).height();
        let mut y = pad + title + gap;

        // Path row: [up] [path field].
        let up = measure(&mut self.up, cx, Constraints::loose(Size::new(inner_w, size.h)));
        let path_w = (inner_w - up.w - gap).max(0);
        let path = measure(&mut self.path, cx, Constraints::fixed_width(path_w));
        place(&mut self.up, pad, y + (path.h - up.h) / 2);
        place(&mut self.path, pad + up.w + gap, y);
        y += path.h + gap;

        // Bottom rows, measured first so the list gets what is left.
        let loose = Constraints::loose(Size::new(inner_w, size.h));
        let accept = measure(&mut self.accept, cx, loose);
        let cancel = measure(&mut self.cancel, cx, loose);
        let hidden = measure(&mut self.hidden, cx, loose);
        let name = measure(&mut self.name, cx, Constraints::fixed_width(inner_w));
        let buttons_y = size.h - pad - accept.h;
        let name_y = buttons_y - gap - name.h;
        place(&mut self.name, pad, name_y);
        place(&mut self.hidden, pad, buttons_y + (accept.h - hidden.h) / 2);
        place(&mut self.accept, size.w - pad - accept.w, buttons_y);
        place(&mut self.cancel, size.w - pad - accept.w - gap - cancel.w, buttons_y);

        self.list_rel = Rect::new(pad, y, inner_w, (name_y - gap - y).max(0));
        self.clamp_scroll(theme.px(ROW_HEIGHT));
        size
    }

    fn paint(&mut self, cx: &mut PaintCx<'_, '_>) {
        let theme = cx.theme;
        let rect = self.base.rect;
        let radius = theme.radius(12.0);
        cx.canvas.fill_rounded(rect, radius, theme.surface);
        cx.canvas.stroke_rounded(rect, radius, theme.pxf(1.0).max(1.0), theme.border);
        let pad = theme.px(PAD);
        let title = Line::new(cx.fonts.metrics(), cx.theme, &self.title, ui_style(theme).bold(), (rect.w - 2 * pad) as f32);
        title.paint(cx, rect.x + pad, rect.y + pad + title.height() / 2, theme.text);
        cx.child(&mut self.up);
        cx.child(&mut self.path);
        cx.child(&mut self.name);
        cx.child(&mut self.hidden);
        cx.child(&mut self.cancel);
        cx.child(&mut self.accept);

        // The list.
        let list = self.list();
        cx.canvas.fill_rounded(list, theme.radius(8.0), theme.background);
        cx.canvas.stroke_rounded(list, theme.radius(8.0), theme.pxf(1.0).max(1.0), theme.border);
        let inside = list.inset(theme.px(1.0));
        cx.canvas.push_clip(inside);
        let row = theme.px(ROW_HEIGHT);
        let style = ui_style(theme);
        let icon_size = theme.px(18.0);
        let first = (self.scroll / row.max(1)).max(0) as usize;
        let last = (((self.scroll + list.h) / row.max(1)) as usize + 1).min(self.shown.len());
        for index in first..last {
            let entry = &self.entries[self.shown[index]];
            let y = list.y + index as i32 * row - self.scroll;
            let r = Rect::new(inside.x, y, inside.w, row);
            if self.selected == Some(index) {
                cx.canvas.fill_rect(r, theme.selection);
            } else if self.hovered == Some(index) {
                cx.canvas.fill_rect(r, theme.surface_hover);
            }
            let (icon, tint) = if entry.is_dir { (Icon::Folder, theme.accent) } else { (Icon::File, theme.muted) };
            let x = r.x + theme.px(10.0);
            cx.icons.draw(cx.canvas, icon, Point::new(x + icon_size / 2, r.center().y), icon_size, tint);
            let size_text = if entry.is_dir { String::new() } else { format_size(entry.size) };
            let size_line = Line::new(cx.fonts.metrics(), cx.theme, &size_text, style, f32::INFINITY);
            let size_x = r.right() - theme.px(18.0) - size_line.width();
            size_line.paint(cx, size_x, r.center().y, theme.muted);
            let name_x = x + icon_size + theme.px(8.0);
            let name = Line::new(cx.fonts.metrics(), cx.theme, &entry.name, style, (size_x - theme.px(12.0) - name_x) as f32);
            name.paint(cx, name_x, r.center().y, theme.text);
        }
        if self.shown.is_empty() {
            let text = if self.entries.is_empty() { "Empty folder" } else { "Nothing matches" };
            let line = Line::new(cx.fonts.metrics(), cx.theme, text, style, list.w as f32);
            line.paint(cx, list.x + (list.w - line.width()) / 2, list.center().y, theme.muted);
        }
        self.bar.paint(cx, inside, self.metrics(row));
        cx.canvas.pop_clip();
    }

    fn event(&mut self, cx: &mut EventCx<'_, M>, event: &Event) -> bool {
        let row = cx.theme.px(ROW_HEIGHT);
        let metrics = self.metrics(row);
        let inside = self.list().inset(cx.theme.px(1.0));
        if let Some(offset) = self.bar.event(self.base.id, cx, event, inside, metrics) {
            self.scroll = offset as i32;
            self.clamp_scroll(row);
            cx.request_paint(self.list());
            return true;
        }
        match event {
            Event::Key(key) if !key.mods.is_command() => {
                let count = self.shown.len();
                let page = (self.list().h / row.max(1)).max(1) as usize;
                let current = self.selected;
                let target = match key.key {
                    Key::Down => Some(current.map_or(0, |i| (i + 1).min(count.saturating_sub(1)))),
                    Key::Up => Some(current.map_or(0, |i| i.saturating_sub(1))),
                    Key::PageDown => Some(current.map_or(0, |i| (i + page).min(count.saturating_sub(1)))),
                    Key::PageUp => Some(current.map_or(0, |i| i.saturating_sub(page))),
                    Key::Enter => {
                        if cx.is_focused(self.path.base().id) {
                            self.accept_path(cx);
                        } else {
                            self.accept(cx);
                        }
                        return true;
                    }
                    Key::Escape => {
                        self.cancel(cx);
                        return true;
                    }
                    _ => return false,
                };
                if count > 0 {
                    self.select(cx, target);
                }
                true
            }
            Event::Key(key) if key.mods.alt && key.key == Key::Up => {
                if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
                    self.enter(cx, parent);
                }
                true
            }
            Event::Key(key) if key.is_ctrl('h') => {
                self.hidden.set_checked(!self.hidden.is_checked());
                self.after_children(cx);
                true
            }
            Event::Wheel { pos, dy, .. } if self.list().contains(*pos) => {
                self.scroll += *dy as i32;
                self.clamp_scroll(row);
                cx.request_paint(self.list());
                true
            }
            Event::PointerMove { pos, .. } if self.list().contains(*pos) => {
                let hovered = self.row_at(*pos, row);
                if hovered != self.hovered {
                    self.hovered = hovered;
                    cx.request_paint(self.list());
                }
                cx.set_hot(self.base.id);
                if hovered.is_some() {
                    cx.set_cursor(Cursor::Pointer);
                }
                true
            }
            Event::PointerLeave => {
                self.hovered = None;
                cx.request_paint(self.list());
                true
            }
            Event::PointerDown { pos, button: PointerButton::Left, clicks, .. } if self.list().contains(*pos) => {
                if let Some(index) = self.row_at(*pos, row) {
                    self.select(cx, Some(index));
                    if *clicks == 2 {
                        self.accept(cx);
                    }
                }
                true
            }
            _ => {
                let handled = route_to_children(self, cx, event);
                self.after_children(cx);
                // The dialog's own surface swallows what lands on it.
                handled || event.position().is_some()
            }
        }
    }

    fn after_descendant_event(&mut self, cx: &mut EventCx<'_, M>) {
        self.after_children(cx);
    }

    fn for_each_child(&mut self, f: &mut dyn FnMut(&mut dyn Widget<M>)) {
        // Tab order: where typing is most useful comes first.
        f(&mut self.name);
        f(&mut self.path);
        f(&mut self.up);
        f(&mut self.hidden);
        f(&mut self.cancel);
        f(&mut self.accept);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Id, Mods, WidgetExt};
    use crate::harness::Harness;
    use crate::layout::Panel;

    const CHOOSER: Id = Id::named(77);

    #[derive(Debug, PartialEq, Clone)]
    enum Msg {
        Chosen(PathBuf),
        Dir(PathBuf),
        Cancelled,
    }

    /// A folder with known content, removed again when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("caute-ui-chooser-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("Photos")).unwrap();
            std::fs::create_dir_all(dir.join("docs")).unwrap();
            std::fs::write(dir.join("notes.txt"), b"hello").unwrap();
            std::fs::write(dir.join("Archive.zip"), vec![0u8; 2048]).unwrap();
            std::fs::write(dir.join(".hidden"), b"").unwrap();
            std::fs::write(dir.join("docs/report.pdf"), b"pdf").unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn harness(chooser: FileChooser<Msg>) -> Harness<Msg> {
        let mut h = Harness::new(Panel::<Msg>::empty(), 800, 600);
        h.ui.show_dialog(chooser.on_cancel(|| Msg::Cancelled).on_dir_change(Msg::Dir).with_id(CHOOSER));
        h.render();
        h
    }

    #[test]
    fn lists_folders_first_and_hides_dot_files() {
        let dir = TempDir::new("list");
        let entries = read_entries(&dir.0, false);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["docs", "Photos", "Archive.zip", "notes.txt"]);
        assert_eq!(entries[2].size, 2048);
        let with_hidden = read_entries(&dir.0, true);
        assert_eq!(with_hidden.len(), 5);
        assert_eq!(with_hidden[2].name, ".hidden");
        assert!(read_entries(&dir.0.join("no such folder"), true).is_empty());
        assert_eq!(filter_entries(&entries, "O"), [0, 1, 3], "docs, Photos, notes.txt");
        assert_eq!(filter_entries(&entries, "  "), [0, 1, 2, 3]);
        assert!(filter_entries(&entries, "xyz").is_empty());
    }

    #[test]
    fn sizes_for_people() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1500), "1.5 KB");
        assert_eq!(format_size(20 * 1024), "20 KB");
        assert_eq!(format_size(3 * 1024 * 1024 + 300_000), "3.3 MB");
        assert_eq!(format_size(u64::MAX), "16777216 TB");
    }

    #[test]
    fn typing_filters_and_enter_opens() {
        let dir = TempDir::new("open");
        let mut h = harness(FileChooser::open(&dir.0, Msg::Chosen));
        // The filter field has the focus from the start.
        h.type_text("not");
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Chosen(dir.0.join("notes.txt"))]);
        assert_eq!(h.ui.layer_count(), 0);
    }

    #[test]
    fn keyboard_walks_into_folders_and_back() {
        let dir = TempDir::new("walk");
        let mut h = harness(FileChooser::open(&dir.0, Msg::Chosen));
        h.key(Key::Down, Mods::NONE); // docs
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Dir(dir.0.join("docs"))]);
        h.key(Key::Down, Mods::NONE);
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Chosen(dir.0.join("docs/report.pdf"))]);

        let mut h = harness(FileChooser::open(dir.0.join("docs"), Msg::Chosen));
        h.key(Key::Up, Mods { alt: true, ..Mods::NONE });
        assert_eq!(h.messages(), [Msg::Dir(dir.0.clone())]);
        h.key(Key::Escape, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Cancelled]);
        assert_eq!(h.ui.layer_count(), 0);
    }

    #[test]
    fn mouse_selects_and_double_click_opens() {
        let dir = TempDir::new("mouse");
        let mut h = harness(FileChooser::open(&dir.0, Msg::Chosen));
        // The dialog is 640x480 in an 800x600 window: at (80, 60). Rows
        // start below the title and the path field.
        let list_top = 60 + 16 + 20 + 10 + 34 + 10;
        let row = |index: i32| list_top + index * 30 + 15;
        h.double_click(200, row(1)); // Photos
        assert_eq!(h.messages(), [Msg::Dir(dir.0.join("Photos"))]);
        h.render();
        // Up button, left of the path field.
        h.click(80 + 16 + 16, 60 + 16 + 20 + 10 + 17);
        assert_eq!(h.messages(), [Msg::Dir(dir.0.clone())]);
        h.render();
        h.click(200, row(3)); // notes.txt
        h.render();
        // The Open button, bottom right.
        h.click(80 + 640 - 16 - 20, 60 + 480 - 16 - 16);
        assert_eq!(h.messages(), [Msg::Chosen(dir.0.join("notes.txt"))]);
    }

    #[test]
    fn hidden_files_toggle_and_path_field() {
        let dir = TempDir::new("hidden");
        let mut h = harness(FileChooser::open(&dir.0, Msg::Chosen));
        let names = |h: &mut Harness<Msg>| -> Vec<String> {
            let mut out = Vec::new();
            h.ui.with::<FileChooser<Msg>, _>(CHOOSER, |c| out = c.visible_names().iter().map(|s| s.to_string()).collect());
            out
        };
        assert_eq!(names(&mut h).len(), 4);
        h.key(Key::Char('h'), Mods::CTRL);
        assert_eq!(names(&mut h).len(), 5);

        // Tab to the path field, type a file's full path, Enter.
        h.key(Key::Tab, Mods::NONE);
        h.key(Key::Char('a'), Mods::CTRL);
        h.type_text(&dir.0.join("docs/report.pdf").to_string_lossy());
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Chosen(dir.0.join("docs/report.pdf"))]);
    }

    #[test]
    fn save_takes_a_name_and_refuses_paths_in_it() {
        let dir = TempDir::new("save");
        let mut h = harness(FileChooser::save(&dir.0, "photo.jpg", Msg::Chosen));
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Chosen(dir.0.join("photo.jpg"))]);

        let mut h = harness(FileChooser::save(&dir.0, "", Msg::Chosen));
        h.key(Key::Enter, Mods::NONE);
        h.type_text("../escape");
        h.key(Key::Enter, Mods::NONE);
        assert!(h.messages().is_empty(), "no name, or a name with a slash: nothing happens");
        assert_eq!(h.ui.layer_count(), 1);
        h.key(Key::Char('a'), Mods::CTRL);
        h.type_text("docs");
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Dir(dir.0.join("docs"))], "a folder's name opens the folder");
        // Clicking a file takes its name.
        h.render();
        let list_top = 60 + 16 + 20 + 10 + 34 + 10;
        h.click(200, list_top + 15);
        h.key(Key::Enter, Mods::NONE);
        assert_eq!(h.messages(), [Msg::Chosen(dir.0.join("docs/report.pdf"))]);
    }

    #[test]
    fn a_missing_start_folder_falls_back_to_one_that_exists() {
        let dir = TempDir::new("missing");
        let chooser = FileChooser::<Msg>::open(dir.0.join("gone/deeper"), Msg::Chosen);
        assert_eq!(chooser.dir(), dir.0);
    }
}
