//! The reports of a group: loading, archiving and deleting them, and their sheet.

use caute_application::state::AppState;
use caute_application::usecases::reports::{can_archive, Archive};
use caute_application::{App, Result};
use caute_domain::{ChatKind, ChatRef, Content, Direction, GroupId, Message, MessageId, Role, Sender};

use super::{Inbox, Presenter, Reply, SheetUpdate};
use crate::chat_list::title;
use crate::format::{date_time, ClockInfo};
use crate::intent::{Intent, ReportReason};
use crate::modal::{Confirm, Menu, MenuItem, Modal, Sheet, SheetKind, SheetLine};

/// Puts data into the open sheets that wait for it.
fn fill(inbox: &Inbox, update: impl Fn(&mut SheetKind) + Send + 'static) {
    inbox.post(Reply::Update(SheetUpdate(Box::new(update))));
}

fn show_reports(inbox: &Inbox, group: GroupId, found: Vec<Message>) {
    fill(inbox, move |kind| {
        if let SheetKind::Reports { group: of, reports } = kind {
            if *of == group {
                *reports = Some(found.clone());
            }
        }
    });
}

fn load_reports(app: &App, inbox: &Inbox, group: GroupId) -> Result<()> {
    show_reports(inbox, group, app.load_reports().execute(group)?);
    Ok(())
}

fn my_role(state: &AppState, group: GroupId) -> Role {
    match state.chat(ChatRef::Group(group)).map(|row| &row.kind) {
        Some(ChatKind::Group { my_role, member: true, .. }) => *my_role,
        _ => Role::Observer,
    }
}

/// The reason of a report as the classic app words it; a reason this
/// program does not know is shown as the core names it.
fn reason_label(report: &Message) -> String {
    let Content::Report { reason } = &report.content else {
        return String::new();
    };
    ReportReason::ALL.into_iter().find(|known| known.code() == reason).map_or_else(|| reason.clone(), |known| known.label().to_owned())
}

fn reporter(report: &Message) -> String {
    match &report.sender {
        Sender::Member { name, .. } => name.clone(),
        _ => "you".to_owned(),
    }
}

/// The label of the entry that leads to the reports, and its hint: for a
/// moderator the reports of the members, for anyone else their own.
pub(crate) fn reports_entry(state: &AppState, group: GroupId) -> Option<SheetLine> {
    let row = state.chat(ChatRef::Group(group))?;
    let ChatKind::Group { my_role, member: true, .. } = row.kind else {
        return None;
    };
    Some(if my_role.can_moderate() {
        let hint = match row.stats.reports {
            0 => String::new(),
            1 => "1 report".to_owned(),
            count => format!("{count} reports"),
        };
        SheetLine::hinted("Member reports…", hint, Intent::ShowReports(group))
    } else {
        SheetLine::action("Your reports to moderators…", Intent::ShowReports(group))
    })
}

/// The lines of the reports sheet.
pub(crate) fn lines(sheet: &Sheet, state: &AppState, clock: &ClockInfo) -> Option<(String, Vec<SheetLine>)> {
    let SheetKind::Reports { group, reports } = &sheet.kind else {
        return None;
    };
    let role = my_role(state, *group);
    let moderator = role.can_moderate();
    let name = state.chat(ChatRef::Group(*group)).map(title).unwrap_or_default();
    let heading = if moderator { "Member reports" } else { "Your reports" };
    let mut lines = Vec::new();
    match reports {
        None => lines.push(SheetLine::Text("Loading…".to_owned())),
        Some(reports) if reports.is_empty() => lines.push(SheetLine::Text(
            if moderator { "No member has reported a message." } else { "You have not reported a message of this group." }.to_owned(),
        )),
        Some(reports) => {
            let waiting = reports.iter().filter(|report| can_archive(role, report)).count();
            if waiting > 0 {
                lines.push(SheetLine::action(
                    if waiting == 1 { "Archive report…".to_owned() } else { format!("Archive all {waiting} reports…") },
                    Intent::ConfirmArchiveAllReports(*group),
                ));
            }
            // Newest first: what waits is at the top.
            for report in reports.iter().rev() {
                let archived = report.deletion.is_some();
                let when = date_time(&report.sent_at, clock).unwrap_or_default();
                lines.push(SheetLine::Header(if archived { format!("{when} · archived report") } else { when }));
                let who = reporter(report);
                let label = match report.direction() {
                    Direction::Sent => format!("You reported: {}", reason_label(report)),
                    Direction::Received => format!("{who} reported: {}", reason_label(report)),
                };
                lines.push(SheetLine::hinted(label, if archived { "archived" } else { "" }, Intent::ShowReportMenu(*group, report.id)));
                let comment = report.text.to_plain();
                if !comment.trim().is_empty() {
                    lines.push(SheetLine::fact("Comment", comment));
                }
                if let Some(quote) = &report.quote {
                    lines.push(SheetLine::fact(&format!("Message of {}", quote.author), quote.text.clone()));
                }
            }
        }
    }
    Some((format!("{heading} · {name}"), lines))
}

impl Presenter {
    pub(crate) fn show_reports(&mut self, group: GroupId) {
        self.push(Modal::Sheet(Sheet::new(SheetKind::Reports { group, reports: None })));
        self.ask(move |app, inbox| load_reports(app, inbox, group));
    }

    fn open_report(&self, group: GroupId, report: MessageId) -> Option<Message> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::Reports { group: of, reports: Some(reports) }, .. }) if *of == group => {
                reports.iter().find(|r| r.id == report).cloned()
            }
            _ => None,
        })
    }

    /// What can be done with one report.
    pub(crate) fn show_report_menu(&mut self, group: GroupId, report: MessageId) {
        let Some(found) = self.open_report(group, report) else {
            return;
        };
        let role = my_role(&self.state, group);
        let mut items = Vec::new();
        if can_archive(role, &found) {
            let archive = |for_all_moderators| Intent::ArchiveReport { group, report, for_all_moderators };
            items.push(MenuItem::new("Archive report", archive(false)).hint("for me"));
            items.push(MenuItem::new("Archive report for all moderators", archive(true)));
        }
        if let Some(reported) = found.quote.as_ref().and_then(|quote| quote.message) {
            items.push(MenuItem::new("Show the reported message", Intent::ShowReportedMessage(group, reported)));
        }
        items.push(MenuItem::new("Delete report…", Intent::ConfirmDeleteReport(group, report)).danger());
        self.push(Modal::Menu(Menu::new(format!("Report: {}", reason_label(&found).to_lowercase()), items)));
    }

    pub(crate) fn archive_report(&mut self, group: GroupId, report: MessageId, for_all_moderators: bool) {
        self.ask(move |app, inbox| {
            let which = Archive::Chosen { reports: vec![report], for_all_moderators };
            show_reports(inbox, group, app.archive_reports().execute(group, which)?);
            inbox.notice(if for_all_moderators { "Report archived for all moderators." } else { "Report archived." });
            Ok(())
        });
    }

    pub(crate) fn confirm_archive_all_reports(&mut self, group: GroupId) {
        self.push(Modal::Confirm(Confirm::new(
            "Archive all reports?",
            "All reports will be archived for you.",
            "Archive",
            Intent::ArchiveAllReports(group),
        )));
    }

    pub(crate) fn archive_all_reports(&mut self, group: GroupId) {
        self.ask(move |app, inbox| {
            show_reports(inbox, group, app.archive_reports().execute(group, Archive::All)?);
            inbox.notice("Reports archived.");
            Ok(())
        });
    }

    pub(crate) fn confirm_delete_report(&mut self, group: GroupId, report: MessageId) {
        let mut confirm = Confirm::new(
            "Delete report?",
            "The report will be deleted from this device. This cannot be undone.",
            "Delete",
            Intent::DeleteReport(group, report),
        );
        confirm.danger = true;
        self.push(Modal::Confirm(confirm));
    }

    pub(crate) fn delete_report(&mut self, group: GroupId, report: MessageId) {
        self.ask(move |app, inbox| {
            show_reports(inbox, group, app.delete_reports().execute(group, &[report])?);
            inbox.notice("Report deleted.");
            Ok(())
        });
    }

    /// Leaves the reports and shows the message a report is about.
    pub(crate) fn show_reported_message(&mut self, group: GroupId, message: MessageId) {
        self.close_layers();
        self.handle_main(Intent::OpenChat(ChatRef::Group(group)));
        self.handle_main(Intent::JumpTo(message));
    }
}
