//! The smallest useful window: a virtual list of rich-text rows, a text
//! area under it, and a background thread that delivers rows through
//! the waker, as a chat core's receiver thread would.
//!
//! ```text
//! cargo run -p caute-ui --example minimal [-- --exit-after-ms 3000]
//! ```

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use caute_ui::{
    column, App, Id, Paint, Panel, RichSpan, RichText, Separator, TextInput, Ui, VirtualList, Waker, Widget,
    WidgetExt, Window, WindowOptions,
};

enum Msg {
    /// From the background thread.
    Arrived(String),
    /// Enter in the text area.
    Typed(String),
}

const LIST: Id = Id::named(1);
const INPUT: Id = Id::named(2);

/// The rows. The list asks for a row's widget when it comes into view,
/// so the data stays with the application.
type Rows = Rc<RefCell<Vec<(bool, String)>>>;

struct Chat {
    rows: Rows,
}

impl Chat {
    fn push(&mut self, mine: bool, text: String, ui: &mut Ui<Msg>) {
        self.rows.borrow_mut().push((mine, text));
        // Stays at the bottom if it was there; otherwise nothing moves.
        ui.with::<VirtualList<Msg>, _>(LIST, |list| list.append(1));
    }
}

impl App<Msg> for Chat {
    fn start(&mut self, ui: &mut Ui<Msg>, _window: &mut Window) {
        ui.focus(Some(INPUT));
    }

    fn update(&mut self, message: Msg, ui: &mut Ui<Msg>, window: &mut Window) {
        match message {
            Msg::Arrived(text) => {
                self.push(false, text, ui);
                window.request_attention();
            }
            Msg::Typed(text) if !text.trim().is_empty() => {
                self.push(true, text, ui);
                ui.with::<TextInput<Msg>, _>(INPUT, |input| input.clear());
                ui.with::<VirtualList<Msg>, _>(LIST, |list| list.scroll_to_bottom());
            }
            Msg::Typed(_) => {}
        }
    }
}

fn row(rows: &Rows, index: usize) -> Box<dyn Widget<Msg>> {
    let rows = rows.borrow();
    let Some((mine, text)) = rows.get(index) else {
        return Panel::empty().boxed();
    };
    let who = if *mine { "me" } else { "thread" };
    let body = RichText::new(vec![RichSpan::new(format!("{who}  ")).bold().color(Paint::Accent), RichSpan::new(text)])
        .selectable();
    let fill = if *mine { Paint::Selection } else { Paint::SurfaceHover };
    Panel::new(Panel::new(body).padding((12.0, 8.0)).background(fill).radius(12.0).max_width(520.0))
        .padding((12.0, 4.0))
        .boxed()
}

fn main() {
    let exit_after = std::env::args()
        .skip_while(|arg| arg != "--exit-after-ms")
        .nth(1)
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis);
    let options = WindowOptions { title: "caute-ui minimal".into(), size: (640, 480), exit_after, ..WindowOptions::default() };
    let result = caute_ui::run(options, |waker: Waker<Msg>| {
        std::thread::spawn(move || {
            for n in 1.. {
                std::thread::sleep(Duration::from_millis(700));
                // False once the window is gone.
                if !waker.send(Msg::Arrived(format!("message {n} 👋 with a link-free, wrapping line of text"))) {
                    break;
                }
            }
        });
        let rows: Rows = Rc::default();
        let for_list = Rc::clone(&rows);
        let list = VirtualList::new(0, move |index| row(&for_list, index)).chat().with_id(LIST);
        let input = TextInput::area()
            .placeholder("Write a message; Enter sends")
            .submit_on_enter()
            .on_submit(|text| Msg::Typed(text.to_owned()))
            .bare()
            .with_id(INPUT);
        let tree = column().flex(1, list).child(Separator::horizontal()).child(Panel::new(input).background(Paint::Surface));
        (Chat { rows }, tree.boxed())
    });
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
