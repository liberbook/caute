//! The screens before the chats: the passphrase, the upgrade question, a
//! failure, the first profile, and the end.

use caute_presentation::modal::Form;
use caute_presentation::{Intent, UnlockStage, UnlockView};
use caute_ui::draw::Align;
use caute_ui::{
    column, row, Button, CrossAlign, Icon, IconView, Label, MainAlign, Paint, Panel, Place, TextInput, Widget,
    WidgetExt,
};

use super::W;
use crate::msg::{field_widget, FieldId, Msg, PASSPHRASE};
use crate::widgets::Watch;

/// A card in the middle of the window.
fn card(content: impl Widget<Msg> + 'static) -> W {
    let card = Panel::new(content).padding(28.0).background(Paint::Surface).border(Paint::Border).radius(14.0).width(420.0);
    Panel::new(card).align(Place::Center, Place::Center).padding(16.0).boxed()
}

fn heading(icon: Icon, tint: Paint, title: &str) -> impl Widget<Msg> {
    column::<Msg>()
        .gap(10.0)
        .align(CrossAlign::Center)
        .child(IconView::new(icon).size(34.0).color(tint))
        .child(Label::new(title).size(19.0).bold().align(Align::Center))
}

fn buttons(back: &str, forward: &str) -> impl Widget<Msg> {
    row::<Msg>()
        .gap(8.0)
        .main_align(MainAlign::End)
        .child(Button::new(back).on_click(|| Msg::Do(Intent::Back)))
        .child(Button::new(forward).primary().on_click(|| Msg::Do(Intent::Activate)))
}

/// The unlock screen in one of its stages.
pub fn unlock(view: &UnlockView) -> W {
    let content = column::<Msg>().gap(16.0);
    match &view.stage {
        UnlockStage::Prompt | UnlockStage::WrongPassphrase | UnlockStage::Busy => {
            let busy = view.stage == UnlockStage::Busy;
            let mut content = content
                .child(heading(Icon::Lock, Paint::Accent, "SimpleX Chat"))
                .child(Label::new("Enter the passphrase of the chat database.").muted().wrap().align(Align::Center));
            if busy {
                content = content.child(Label::new("Opening the database…").align(Align::Center));
            } else {
                let field = TextInput::password()
                    .placeholder("Passphrase")
                    .on_change(|_| Msg::Text(FieldId::Passphrase))
                    .with_id(PASSPHRASE);
                content = content.child(field);
                if view.stage == UnlockStage::WrongPassphrase {
                    content = content.child(Label::new("Wrong passphrase. Try again.").color(Paint::Danger).align(Align::Center));
                }
                let open = Button::new("Unlock").primary().on_click(|| Msg::Do(Intent::Activate));
                content = content.child(row::<Msg>().main_align(MainAlign::End).child(open));
            }
            card(content)
        }
        UnlockStage::NewDatabase { repeat, problem } => {
            let ask = if *repeat {
                "Type the passphrase once more."
            } else {
                "There is no chat database here yet. Choose a passphrase to encrypt it with, or leave the field empty to go on without one."
            };
            let field = TextInput::password()
                .placeholder(if *repeat { "Passphrase again" } else { "New passphrase" })
                .on_change(|_| Msg::Text(FieldId::Passphrase))
                .with_id(PASSPHRASE);
            let mut content = content
                .child(heading(Icon::Lock, Paint::Accent, "A new chat database"))
                .child(Label::new(ask).muted().wrap().align(Align::Center))
                .child(field);
            if let Some(problem) = problem {
                content = content.child(Label::new(problem).color(Paint::Danger).wrap().align(Align::Center));
            }
            let next = Button::new(if *repeat { "Create" } else { "Continue" }).primary().on_click(|| Msg::Do(Intent::Activate));
            card(content.child(row::<Msg>().main_align(MainAlign::End).child(next)))
        }
        UnlockStage::Upgrade { details } => card(
            content
                .child(heading(Icon::Info, Paint::Accent, "The database needs an upgrade"))
                .child(Label::new("This version of the chat core uses a newer database format. After the upgrade, older versions of SimpleX Chat cannot open this database.").wrap())
                .child(Label::new(details).size(12.5).muted().wrap().max_lines(8))
                .child(buttons("Quit", "Upgrade")),
        ),
        UnlockStage::Failed { reason } => card(
            content
                .child(heading(Icon::Warning, Paint::Danger, "The chat could not be started"))
                .child(Label::new(reason).wrap().max_lines(14))
                .child(buttons("Quit", "Try again")),
        ),
    }
}

/// The form of the first profile. Its fields keep their widgets while the
/// screen is shown.
pub fn first_profile(form: &Form) -> W {
    let mut content = column::<Msg>().gap(12.0).child(heading(Icon::User, Paint::Accent, &form.title));
    if !form.note.is_empty() {
        content = content.child(Label::new(&form.note).muted().wrap().align(Align::Center));
    }
    for (index, field) in form.fields.iter().enumerate() {
        let which = FieldId::FirstProfile(index);
        let input = TextInput::field().text_value(field.input.text()).on_change(move |_| Msg::Text(which)).with_id(field_widget(which));
        content = content
            .child(column::<Msg>().gap(4.0).child(Label::new(&field.label).size(12.5).muted()).child(Watch::new(input, move || Msg::FieldPressed(which))));
    }
    let create = Button::new(&form.submit_label).primary().on_click(|| Msg::SubmitForm);
    card(content.child(row::<Msg>().main_align(MainAlign::End).child(create)))
}

/// While the chat is stopped (in the official app, on the same data).
pub fn stopped() -> W {
    card(
        column::<Msg>()
            .gap(16.0)
            .child(heading(Icon::Info, Paint::Muted, "The chat is stopped"))
            .child(Label::new("No messages are sent or received.").muted().wrap().align(Align::Center))
            .child(buttons("Quit", "Start chat")),
    )
}
