//! Opening the database, starting and stopping the core, and its events.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use caute_application::events::{DomainEvent, Occurrence};
use caute_application::ports::{EventStream, OpenOutcome, Session};
use caute_application::{AppError, Result};
use caute_domain::ProfileId;
use caute_ffi::Core;
use caute_wire::commands;
use caute_wire::model::{MigrationError, MigrationResult};
use caute_wire::responses::Response;
use caute_wire::Reply;

use crate::errors;
use crate::gateway::{CoreGateway, Queued, Row};
use crate::map;
use crate::picture;

/// What the core may do about pending migrations.
/// `yesUpDown` (which can roll a newer database back, losing data) is
/// deliberately not among them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    /// Change nothing; report what would be needed.
    Report,
    /// Apply upgrades.
    Upgrade,
}

impl Confirmation {
    fn word(self) -> &'static str {
        match self {
            Self::Report => "error",
            Self::Upgrade => "yesUp",
        }
    }
}

/// What a migration report means; `Retry` when an upgrade is needed and allowed.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Done(OpenOutcome),
    Upgrade,
}

fn verdict(report: &str, allow_upgrade: bool, attempted: Confirmation) -> Verdict {
    let failed = |text: String| Verdict::Done(OpenOutcome::Failed(text));
    let Ok(result) = serde_json::from_str::<MigrationResult>(report) else {
        return failed(format!("The chat core gave an unreadable report: {report:.120}"));
    };
    match result {
        MigrationResult::Ok => Verdict::Done(OpenOutcome::Opened),
        MigrationResult::ErrorNotADatabase { .. } => Verdict::Done(OpenOutcome::WrongPassphrase),
        MigrationResult::ErrorMigration { migration_error, .. } => match migration_error {
            MigrationError::Upgrade { .. } if allow_upgrade && attempted == Confirmation::Report => Verdict::Upgrade,
            MigrationError::Upgrade { up_migrations } => {
                let names: Vec<&str> = up_migrations.iter().map(|migration| migration.up_name.as_str()).collect();
                Verdict::Done(OpenOutcome::UpgradeNeeded {
                    details: format!("{} database migration(s) will be applied: {}", names.len(), names.join(", ")),
                })
            }
            MigrationError::Downgrade { down_migrations } => failed(format!(
                "The database was used by a newer version of SimpleX Chat ({} newer migration(s): {}). \
                 Update the chat core; this program never downgrades a database.",
                down_migrations.len(),
                down_migrations.join(", ")
            )),
            MigrationError::Mismatch { mtr_error } => {
                failed(format!("The database migrations do not match this version of the chat core ({}).", mtr_error.tag))
            }
            MigrationError::Unknown(unknown) => failed(format!("The database cannot be migrated ({}).", unknown.tag)),
        },
        MigrationResult::ErrorSql { sql_error, .. } => failed(format!("Database error: {sql_error}")),
        MigrationResult::ErrorKeychain => failed("The passphrase could not be read from the keychain.".to_owned()),
        MigrationResult::InvalidConfirmation => failed("The chat core did not accept the migration confirmation.".to_owned()),
        MigrationResult::Unknown(unknown) => failed(format!("The database could not be opened ({}).", unknown.tag)),
    }
}

impl Session for CoreGateway {
    fn open(&self, passphrase: &str, allow_upgrade: bool) -> Result<OpenOutcome> {
        if self.is_open() {
            return Ok(OpenOutcome::Opened);
        }
        std::fs::create_dir_all(&self.config.data_dir).map_err(|error| errors::io_error("The data folder", &error))?;
        for folder in self.folders.all() {
            std::fs::create_dir_all(folder).map_err(|error| errors::io_error("The data folder", &error))?;
        }
        let runtime = self.runtime()?;
        let mut confirmation = Confirmation::Report;
        let core = loop {
            let opened = runtime
                .open(&self.folders.database_prefix, passphrase, confirmation.word())
                .map_err(|error| errors::ffi_error(&error))?;
            match verdict(&opened.report, allow_upgrade, confirmation) {
                Verdict::Upgrade => confirmation = Confirmation::Upgrade,
                Verdict::Done(OpenOutcome::Opened) => match opened.core {
                    Some(core) => break core,
                    None => return Ok(OpenOutcome::Failed("The chat core reported success but did not open the database.".into())),
                },
                Verdict::Done(outcome) => return Ok(outcome),
            }
        };
        self.forget_session();
        self.set_core(Some(core));
        // Decrypted copies left by a run that ended without stopping.
        self.remove_decrypted_copies();

        // The same first commands, in the same order, as the official app.
        let folder = |path: &std::path::Path| path.to_string_lossy().into_owned();
        let folders = &self.folders;
        self.perform(&commands::set_file_paths(
            &folder(&folders.files),
            &folder(&folders.temp),
            &folder(&folders.assets),
            &folder(&folders.remote_hosts),
        ))?;
        self.perform(&commands::set_encrypt_local_files(self.encrypts_local_files()))?;
        if let Ok(Response::ActiveUser { user }) = self.ask(&commands::show_active_user())? {
            self.set_active_user(Some(user.user_id));
        }
        Ok(OpenOutcome::Opened)
    }

    fn start(&self) -> Result<()> {
        // The core does not keep network settings: they go in before it connects.
        // If the core refuses them the chat is not started: connecting with
        // other settings than the user's (without their proxy) is worse than
        // not connecting.
        if let Some(network) = &self.network_config() {
            self.perform(&commands::set_network_config(&network.to_json())).map_err(|error| {
                AppError::Core(format!("The saved network settings were not accepted, so the chat was not started ({error})."))
            })?;
        }
        match self.request(&commands::start_chat(true))? {
            Response::ChatStarted | Response::ChatRunning => Ok(()),
            other => Err(unexpected("/_start", &other)),
        }
    }

    fn stop(&self) -> Result<()> {
        if !self.is_open() {
            return Ok(());
        }
        // A chat that was never started has nothing to stop.
        let stopped = match self.ask(&commands::stop_chat())? {
            Ok(_) => Ok(()),
            Err(error) if error.reason() == "chatNotStarted" => Ok(()),
            Err(error) => Err(errors::chat_error(&error)),
        };
        // Taking the core out of its slot waits for commands other threads
        // have in flight, and nothing new reaches the core afterwards: the
        // store is closed only when this program is done with it.
        let closed = match self.set_core(None) {
            Some(core) => core.close_store().map_err(|error| errors::ffi_error(&error)),
            None => Ok(()),
        };
        self.forget_session();
        self.remove_decrypted_copies();
        stopped.and(closed)
    }

    fn version(&self) -> Result<String> {
        match self.request(&commands::show_version())? {
            Response::VersionInfo { version_info } => Ok(version_info.version),
            other => Err(unexpected("/version", &other)),
        }
    }
}

impl EventStream for CoreGateway {
    /// Sleeps until an event is queued (by the receiving thread or by a
    /// command), the database opens or closes, or the time is up. Nothing
    /// polls: an idle program does not wake up here.
    fn next(&self, timeout: Duration) -> Result<Option<Occurrence>> {
        let occurrence = |queued: Queued| Occurrence { profile: queued.owner.map(ProfileId), event: queued.event };
        Ok(self.wait_pending(timeout).map(occurrence))
    }
}

/// How long the receiving thread waits in the core at a time. It is woken
/// only by an event or by this time running out (the core has no other way),
/// so this is the idle wake-up rate, and the longest that closing the
/// database waits for the thread.
const RECEIVE_WAIT: Duration = Duration::from_secs(1);

impl CoreGateway {
    /// The receiving thread: takes the core's events in while the database
    /// is open, until told to stop.
    pub(crate) fn receive_events(&self, core: &Core, stop: &AtomicBool) {
        let micros = i32::try_from(RECEIVE_WAIT.as_micros()).unwrap_or(i32::MAX);
        while !stop.load(Ordering::SeqCst) {
            match core.receive(micros) {
                Ok(Some(event)) => self.take_in(core, &event),
                Ok(None) => {}
                Err(error) => {
                    self.queue_global(DomainEvent::Problem(errors::ffi_error(&error).to_string()));
                    std::thread::sleep(RECEIVE_WAIT);
                }
            }
        }
    }
}

/// How many waiting events are worked through before chat rows are read.
const BURST: usize = 256;

impl CoreGateway {
    /// Turns one event of the core into pending events for the application.
    ///
    /// When the event changes a chat's row, the row is read from the database,
    /// and what is read may already include messages whose own events are
    /// still waiting in the core's queue. Announcing those afterwards would
    /// count them twice. So the events that are already waiting are worked
    /// through first, and the rows are read and announced last: the counters
    /// in them are the final word.
    fn take_in(&self, core: &Core, event: &str) {
        let mut rows = Vec::new();
        self.absorb(event, &mut rows);
        if rows.is_empty() {
            return;
        }
        for _ in 0..BURST {
            // A millisecond is "what is there now" without a busy loop.
            match core.receive(1_000) {
                Ok(Some(waiting)) => self.absorb(&waiting, &mut rows),
                _ => break,
            }
        }
        self.announce_rows(rows);
    }

    /// Announces what one event means, except the chat rows it asks for.
    /// An event that cannot be read or means nothing here is skipped.
    ///
    /// An event is about the profile the core names in it (or the active one
    /// when it names none). Only the active profile's events reach the
    /// application's state; another profile's new messages become a
    /// notification at most (never for a hidden or muted profile).
    fn absorb(&self, event: &str, rows: &mut Vec<Row>) {
        self.recorder.note(caute_application::ports::ConsoleKind::Event, event);
        match caute_wire::decode(event) {
            // The caller must not show up in another profile.
            Ok(Reply::Result { response, .. }) if self.is_silent_call(&response) => {}
            Ok(Reply::Result { user_id, response }) => {
                let active = self.active_user();
                let owner = user_id.or(active);
                let wanted = if self.auto_receives_media() { auto_received(&response) } else { Vec::new() };
                if map::event::is_global(&response) {
                    self.announce_except_rows(None, map::event::translate(*response), rows);
                } else if owner == active {
                    self.announce_except_rows(owner, map::event::translate(*response), rows);
                } else if let Some(user) = owner {
                    self.notify_other_profile(user, *response);
                }
                for file in wanted {
                    self.auto_receive(file, owner);
                }
            }
            Ok(Reply::Error(error)) => {
                if let Some(problem) = map::event::problem(&error) {
                    self.announce_except_rows(None, vec![map::event::Outcome::Event(problem)], rows);
                }
            }
            Err(_) => {}
        }
    }

    /// A call to a profile that is not active and is hidden or muted: the
    /// classic app does not ring for it either (`reportNewIncomingCall`).
    fn is_silent_call(&self, response: &Response) -> bool {
        let Response::CallInvitation { call_invitation } = response else { return false };
        let Some(called) = call_invitation.user.as_ref().map(map::profile::profile) else { return false };
        self.active_user() != Some(called.id.0) && (called.hidden || !called.notifications)
    }

    /// New messages of a profile that is not active: a notification, when
    /// the profile is known, visible and not muted (the classic app's
    /// `showNotifications`). Nothing else of that profile is announced.
    fn notify_other_profile(&self, user: i64, response: Response) {
        if !matches!(response, Response::NewChatItems { .. }) {
            return;
        }
        let Some(profile) = self.known_profile(user) else { return };
        if profile.hidden || !profile.notifications {
            return;
        }
        for outcome in map::event::translate(response) {
            if let map::event::Outcome::Messages { info, messages, .. } = outcome {
                if let Some(chat) = map::chat::chat_from_info(&info) {
                    self.queue_global(DomainEvent::ProfileMessages { profile: profile.clone(), chat, messages });
                }
            }
        }
    }

    /// Asks for a file without the user, as the classic app does for small
    /// media of every profile. What the core answers is announced for the
    /// profile the file belongs to, so it reaches the state only while that
    /// profile is active. Unasked, so a refusal (unknown relays, cancelled)
    /// is not reported: the file stays offered and the user can ask.
    fn auto_receive(&self, file: i64, owner: Option<i64>) {
        let command = commands::receive_file(file, self.config.approve_unknown_file_relays, self.encrypts_local_files(), None);
        if let Ok(accepted @ Response::RcvFileAccepted { .. }) = self.request(&command) {
            let mut rows = Vec::new();
            self.announce_except_rows(owner, map::event::translate(accepted), &mut rows);
            self.announce_rows(rows);
        }
    }
}

/// The files of newly received messages that are downloaded without asking:
/// small pictures, videos and voice messages, by the classic app's rule
/// (`processReceivedMsg` in its `SimpleXAPI.kt`).
fn auto_received(response: &Response) -> Vec<i64> {
    use caute_wire::model::{CIContent, CIFileStatus, MsgContent};
    let Response::NewChatItems { chat_items } = response else {
        return Vec::new();
    };
    chat_items
        .iter()
        .filter_map(|item| {
            let item = &item.chat_item;
            let file = item.file.as_ref()?;
            let CIContent::RcvMsgContent { msg_content } = &item.content else { return None };
            let limit = match msg_content {
                MsgContent::Image { .. } | MsgContent::Voice { .. } => picture::AUTO_RECEIVE_IMAGE_BYTES,
                MsgContent::Video { .. } => picture::AUTO_RECEIVE_VIDEO_BYTES,
                _ => return None,
            };
            (file.file_size <= limit && matches!(file.file_status, CIFileStatus::RcvInvitation)).then_some(file.file_id)
        })
        .collect()
}

/// The error for a response of a kind the caller did not expect.
pub(crate) fn unexpected(command: &str, response: &Response) -> AppError {
    let shown = format!("{response:?}");
    let tag = response.unknown_tag().map_or_else(
        || shown.split([' ', '{', '(']).next().unwrap_or("?").to_owned(),
        str::to_owned,
    );
    errors::unexpected(command, &tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(outcome: OpenOutcome) -> Verdict {
        Verdict::Done(outcome)
    }

    const UPGRADE: &str =
        r#"{"type":"errorMigration","dbFile":"x_chat.db","migrationError":{"type":"upgrade","upMigrations":[{"upName":"m1","withDown":true},{"upName":"m2","withDown":false}]}}"#;

    #[test]
    fn a_good_report_opens() {
        assert_eq!(verdict(include_str!("../../../fixtures/core-7.1.6/migrate_init.json"), false, Confirmation::Report), done(OpenOutcome::Opened));
    }

    #[test]
    fn a_wrong_passphrase_is_recognised() {
        let report = r#"{"type":"errorNotADatabase","dbFile":"/d/simplex_v1_chat.db"}"#;
        assert_eq!(verdict(report, true, Confirmation::Report), done(OpenOutcome::WrongPassphrase));
    }

    #[test]
    fn an_upgrade_waits_for_the_users_consent() {
        let Verdict::Done(OpenOutcome::UpgradeNeeded { details }) = verdict(UPGRADE, false, Confirmation::Report) else {
            panic!("expected the upgrade to be reported")
        };
        assert_eq!(details, "2 database migration(s) will be applied: m1, m2");
        assert_eq!(verdict(UPGRADE, true, Confirmation::Report), Verdict::Upgrade);
        // Asked to upgrade and still not upgraded: report it, do not loop.
        assert!(matches!(verdict(UPGRADE, true, Confirmation::Upgrade), Verdict::Done(OpenOutcome::UpgradeNeeded { .. })));
    }

    #[test]
    fn a_newer_database_is_never_downgraded() {
        let report = r#"{"type":"errorMigration","dbFile":"x","migrationError":{"type":"downgrade","downMigrations":["m9"]}}"#;
        for allow in [false, true] {
            let Verdict::Done(OpenOutcome::Failed(text)) = verdict(report, allow, Confirmation::Report) else {
                panic!("a downgrade must fail")
            };
            assert!(text.contains("newer version") && text.contains("m9"));
        }
        assert_eq!(Confirmation::Report.word(), "error");
        assert_eq!(Confirmation::Upgrade.word(), "yesUp");
    }

    #[test]
    fn other_reports_fail_with_a_readable_text() {
        let failed = |report: &str| match verdict(report, true, Confirmation::Report) {
            Verdict::Done(OpenOutcome::Failed(text)) => text,
            other => panic!("expected a failure, got {other:?}"),
        };
        assert_eq!(failed(r#"{"type":"errorSQL","dbFile":"x","migrationSQLError":"disk I/O error"}"#), "Database error: disk I/O error");
        assert!(failed(r#"{"type":"errorKeychain"}"#).contains("keychain"));
        assert!(failed(r#"{"type":"somethingNew"}"#).contains("somethingNew"));
        assert!(failed("not json").contains("unreadable"));
        assert!(failed(r#"{"type":"errorMigration","dbFile":"x","migrationError":{"type":"migrationError","mtrError":{"type":"different"}}}"#).contains("different"));
    }

    #[test]
    fn small_received_media_is_asked_for_without_the_user() {
        let event = |content: &str, size: i64, status: &str, direction: &str| {
            let json = format!(
                r#"{{"result":{{"type":"newChatItems","chatItems":[{{"chatInfo":{{"type":"local","noteFolder":{{"noteFolderId":1,"chatTs":""}}}},
                "chatItem":{{"chatDir":{{"type":"{direction}"}},"meta":{{"itemId":5,"itemTs":"2026-12-21T10:00:00Z","itemText":"","itemStatus":{{"type":"rcvNew"}}}},
                "content":{{"type":"{}","msgContent":{content}}},
                "file":{{"fileId":7,"fileName":"f","fileSize":{size},"fileStatus":{{"type":"{status}"}}}}}}}}]}}}}"#,
                if direction == "directRcv" { "rcvMsgContent" } else { "sndMsgContent" }
            );
            match caute_wire::decode(&json) {
                Ok(Reply::Result { response, .. }) => auto_received(&response),
                other => panic!("not an event: {other:?}"),
            }
        };
        let image = r#"{"type":"image","text":"","image":"data:x"}"#;
        let voice = r#"{"type":"voice","text":"","duration":3}"#;
        let video = r#"{"type":"video","text":"","image":"data:x","duration":3}"#;
        let file = r#"{"type":"file","text":""}"#;
        assert_eq!(event(image, 200_000, "rcvInvitation", "directRcv"), [7]);
        assert_eq!(event(image, 522_240, "rcvInvitation", "directRcv"), [7]);
        assert!(event(image, 522_241, "rcvInvitation", "directRcv").is_empty(), "a large picture waits for the user");
        assert_eq!(event(voice, 100_000, "rcvInvitation", "directRcv"), [7]);
        assert_eq!(event(video, 1_047_552, "rcvInvitation", "directRcv"), [7]);
        assert!(event(video, 1_047_553, "rcvInvitation", "directRcv").is_empty());
        assert!(event(file, 10, "rcvInvitation", "directRcv").is_empty(), "plain files are never fetched unasked");
        assert!(event(image, 10, "rcvAccepted", "directRcv").is_empty(), "what is on its way is not asked for twice");
        assert!(event(image, 10, "sndStored", "directSnd").is_empty(), "sent pictures are not received");
        assert!(auto_received(&Response::CmdOk).is_empty());
    }

    /// A gateway without a core, with profile 1 of the recording active and
    /// profile 2 hidden.
    fn gateway() -> std::sync::Arc<CoreGateway> {
        let gateway = CoreGateway::new(crate::GatewayConfig::new("/nonexistent/caute-gateway-events-test"));
        gateway.set_active_user(Some(1));
        gateway
    }

    fn events(gateway: &CoreGateway) -> Vec<DomainEvent> {
        std::iter::from_fn(|| gateway.next_pending()).collect()
    }

    // review: map/event.rs:314
    #[test]
    fn a_call_to_a_hidden_or_muted_profile_is_not_announced() {
        use serde_json::{json, Value};
        let recorded = |json: &str| serde_json::from_str::<Value>(json).unwrap();
        let users = recorded(include_str!("../../../fixtures/core-7.1.6/response_users_hidden.json"));
        let contact = recorded(include_str!("../../../fixtures/core-7.1.6/event_contact_connected.json"));
        let call = |user: Value| {
            let invitation = json!({
                "user": user, "contact": contact["result"]["contact"], "callUUID": "x", "callTs": "2026-12-21T10:00:00Z",
                "callType": {"media": "audio", "capabilities": {"encryption": true}}
            });
            json!({"result": {"type": "callInvitation", "callInvitation": invitation}}).to_string()
        };
        let announced = |user: Value| {
            let gateway = gateway();
            gateway.absorb(&call(user), &mut Vec::new());
            events(&gateway).iter().filter(|event| matches!(event, DomainEvent::IncomingCall { .. })).count()
        };
        let [active, hidden] = [0, 1].map(|at| users["result"]["users"][at]["user"].clone());
        assert_eq!(announced(hidden.clone()), 0, "a hidden profile");
        let mut other = hidden;
        other.as_object_mut().unwrap().remove("viewPwdHash");
        assert_eq!(announced(other.clone()), 0, "a muted profile");
        other["showNtfs"] = json!(true);
        assert_eq!(announced(other), 1, "another profile");
        let mut muted = active;
        muted["showNtfs"] = json!(false);
        assert_eq!(announced(muted), 1, "the active profile, muted or not");
    }

    // review: profiles.rs:43
    #[test]
    fn a_profile_muted_or_hidden_while_the_program_runs_stops_notifying() {
        use crate::map::fixtures::{fixture, response};
        let mut message: serde_json::Value = serde_json::from_str(fixture!("event_new_chat_items_text")).unwrap();
        message["result"]["user"]["userId"] = 2.into();
        let notified = |gateway: &CoreGateway| {
            gateway.absorb(&message.to_string(), &mut Vec::new());
            events(gateway).iter().filter(|event| matches!(event, DomainEvent::ProfileMessages { .. })).count()
        };
        let Response::UserPrivacy { updated_user } = response(fixture!("response_user_privacy_hidden")) else { panic!() };
        let mut muted = updated_user.clone();
        muted.view_pwd_hash = None;
        let mut heard = muted.clone();
        heard.show_ntfs = true;
        for silent in [updated_user, muted] {
            let gateway = gateway();
            gateway.remember_profiles(&[map::profile::profile(&heard)]);
            assert_eq!(notified(&gateway), 1);
            gateway.took_change("/_mute user 2", Response::UserPrivacy { updated_user: silent }).unwrap();
            assert_eq!(notified(&gateway), 0);
            gateway.took_change("/_unmute user 2", Response::UserPrivacy { updated_user: heard.clone() }).unwrap();
            assert_eq!(notified(&gateway), 1);
        }
    }

    #[test]
    fn unexpected_answers_are_named() {
        let error = unexpected("/_start main=on", &Response::CmdOk);
        assert_eq!(error.to_string(), "Unexpected answer `CmdOk` to `/_start` from the chat core");
    }
}
