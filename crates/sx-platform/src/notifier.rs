//! Desktop notifications: `org.freedesktop.Notifications` over the session
//! bus, with `notify-send` as a content-free fallback.
//!
//! [`DesktopNotifier::notify`] never blocks: it puts the notification in a
//! small queue and returns; one thread (`sx-notify`) talks to the bus. When
//! the queue is full (the bus is stuck) new notifications are dropped: they
//! are hints, and a later message brings a new one.
//!
//! Per the notification spec: the summary is the chat's name, the body is
//! the text, escaped when the server reads markup and left out when the
//! server shows no body. Notifications with the same title replace each
//! other (`replaces_id`), so a burst from one chat updates one bubble
//! instead of stacking. A click on a notification (the `default` action) is
//! reported through the hook given at construction.
//!
//! Without a session bus, the `notify-send` program is the fallback; its
//! command line is readable by every local user, so it is given only
//! "New message", never a name or a text (see `notify_send`).

mod notify_send;

use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use sx_application::ports::Notifier;
use sx_dbus::{Kind, Message, MessageReader, Sender, Value, BUS_NAME, BUS_PATH};

use notify_send::{escape_markup, shorten, single_line, NotifySend, MAX_TEXT_CHARS, MAX_TITLE_CHARS};

/// The name shown by notification servers that show one.
pub(crate) const APP_NAME: &str = "SimpleX Lite";
/// The installed icon's name (`install.sh` puts `simplex-lite.svg` and PNG sizes in the hicolor theme).
const APP_ICON: &str = "simplex-lite";
/// The text the `notify-send` fallback shows instead of a name and a text.
const CONTENT_FREE_TITLE: &str = APP_NAME;
const CONTENT_FREE_TEXT: &str = "New message";

const SERVICE: &str = "org.freedesktop.Notifications";
const SERVICE_PATH: &str = "/org/freedesktop/Notifications";
/// How long a bubble stays, in milliseconds. Long enough to read a line,
/// short enough that a few chats do not cover the screen.
const EXPIRE_MS: i32 = 10_000;
/// Notifications waiting for the thread; more are dropped.
const QUEUE: usize = 16;
/// How long a reply from the bus or the server is waited for.
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
/// After a failed connection, the bus is not tried again before this.
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// Titles remembered for replacing; when more, the memory starts afresh.
const MAX_REMEMBERED: usize = 256;

/// Called when the user clicks a notification (its default action). Runs on
/// the notifier's reading thread: it should only post an event.
pub type ActivateHook = Arc<dyn Fn() + Send + Sync>;

/// Opens a fresh stream to the session bus; tests hand in a socket pair.
type Connector = Box<dyn Fn() -> io::Result<UnixStream> + Send>;

/// Shows desktop notifications; see the module notes.
pub struct DesktopNotifier {
    queue: SyncSender<Job>,
}

impl std::fmt::Debug for DesktopNotifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopNotifier").finish_non_exhaustive()
    }
}

struct Job {
    title: String,
    text: String,
}

impl DesktopNotifier {
    /// Uses the session bus of this process's environment, else
    /// `notify-send` when installed, else nothing. `on_activate` is called
    /// when a notification is clicked; with `None` no action is offered.
    pub fn start(on_activate: Option<ActivateHook>) -> Self {
        let address = sx_dbus::session_address();
        let connect: Connector = Box::new(move || match &address {
            Some(address) => sx_dbus::connect(address),
            None => Err(io::ErrorKind::NotFound.into()),
        });
        Self::start_with(connect, NotifySend::detect(), on_activate)
    }

    fn start_with(connect: Connector, fallback: NotifySend, on_activate: Option<ActivateHook>) -> Self {
        let (queue, jobs) = mpsc::sync_channel(QUEUE);
        let worker = Worker {
            connect,
            fallback,
            on_activate,
            link: None,
            failed_at: None,
            ids: Arc::new(Mutex::new(HashMap::new())),
        };
        // Without the thread, notifications are simply not shown.
        let _ = thread::Builder::new().name("sx-notify".into()).spawn(move || worker.run(jobs));
        Self { queue }
    }
}

impl Notifier for DesktopNotifier {
    fn notify(&self, title: &str, text: &str) {
        let job = Job { title: title.to_owned(), text: text.to_owned() };
        // Full: the bus is stuck, drop it. Disconnected: no thread, no notifications.
        let _ = self.queue.try_send(job);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// What the server can show, asked once per connection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Capabilities {
    body: bool,
    markup: bool,
    actions: bool,
}

impl Capabilities {
    fn from_reply(body: &[Value]) -> Self {
        let names: Vec<&str> = body.first().and_then(Value::items).unwrap_or(&[]).iter().filter_map(Value::as_str).collect();
        Self { body: names.contains(&"body"), markup: names.contains(&"body-markup"), actions: names.contains(&"actions") }
    }
}

/// Title -> the id the server gave its last notification, for replacing;
/// shared with the reading thread, which forgets closed ones.
type Ids = Arc<Mutex<HashMap<String, u32>>>;

/// One live connection to the bus.
struct Link {
    sender: Arc<Sender>,
    /// Replies to our calls, from the reading thread; closed when the bus goes.
    replies: Receiver<Message>,
    capabilities: Capabilities,
}

impl Drop for Link {
    fn drop(&mut self) {
        // Wakes the reading thread so it ends with the link.
        self.sender.shutdown();
    }
}

impl Link {
    /// Calls a method and waits for its reply (`None`: no reply, or the bus is gone).
    fn call(&self, message: &Message) -> Result<Message, Lost> {
        let serial = self.sender.send(message).map_err(|_| Lost)?;
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.replies.recv_timeout(left) {
                Ok(reply) if reply.reply_serial == Some(serial) => return Ok(reply),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Err(Lost),
                Err(RecvTimeoutError::Disconnected) => return Err(Lost),
            }
        }
    }
}

/// The connection is unusable (closed, or not answering).
#[derive(Debug)]
struct Lost;

struct Worker {
    connect: Connector,
    fallback: NotifySend,
    on_activate: Option<ActivateHook>,
    link: Option<Link>,
    failed_at: Option<Instant>,
    ids: Ids,
}

impl Worker {
    fn run(mut self, jobs: Receiver<Job>) {
        // Ends when the notifier is dropped; dropping the link ends the reader.
        while let Ok(job) = jobs.recv() {
            self.show(&job);
        }
    }

    fn show(&mut self, job: &Job) {
        // A connection lost since the last notification is made again once.
        for _ in 0..2 {
            if self.link.is_none() && !self.reconnect() {
                return;
            }
            let Some(link) = &self.link else { return };
            match self.send(link, job) {
                Ok(()) => return,
                Err(Lost) => self.link = None,
            }
        }
    }

    /// Makes a new connection; false when there is none. When the bus
    /// cannot be reached at all, the content-free fallback is used.
    fn reconnect(&mut self) -> bool {
        if self.failed_at.is_some_and(|at| at.elapsed() < RETRY_AFTER) {
            return false;
        }
        match self.open() {
            Ok(link) => {
                self.failed_at = None;
                self.link = Some(link);
                true
            }
            Err(Unreachable::Bus) => {
                self.failed_at = Some(Instant::now());
                // Never the real title or text: see `notify_send`.
                self.fallback.notify(CONTENT_FREE_TITLE, CONTENT_FREE_TEXT);
                false
            }
            // A bus without a notification server: stay silent.
            Err(Unreachable::Server) => {
                self.failed_at = Some(Instant::now());
                false
            }
        }
    }

    fn open(&self) -> Result<Link, Unreachable> {
        let stream = (self.connect)().map_err(|_| Unreachable::Bus)?;
        let sender = Arc::new(Sender::new(&stream).map_err(|_| Unreachable::Bus)?);
        let connection = sx_dbus::handshake(stream, Arc::clone(&sender)).map_err(|_| Unreachable::Bus)?;
        let (replies_in, replies) = mpsc::channel();
        let reader = Reader { reader: connection.reader, replies: replies_in, ids: Arc::clone(&self.ids), on_activate: self.on_activate.clone() };
        thread::Builder::new().name("sx-notify-read".into()).spawn(move || reader.run()).map_err(|_| Unreachable::Bus)?;
        let mut link = Link { sender, replies, capabilities: Capabilities::default() };
        let filter = "type='signal',interface='org.freedesktop.Notifications'";
        let add_match = Message::call(BUS_NAME, BUS_PATH, BUS_NAME, "AddMatch", vec![Value::str(filter)]);
        link.call(&add_match).map_err(|_| Unreachable::Bus)?;
        let reply = link.call(&Message::call(SERVICE, SERVICE_PATH, SERVICE, "GetCapabilities", vec![])).map_err(|_| Unreachable::Bus)?;
        if reply.kind != Kind::Return {
            return Err(Unreachable::Server);
        }
        link.capabilities = Capabilities::from_reply(&reply.body);
        // Notifications shown before a reconnect belong to the old server.
        lock(&self.ids).clear();
        Ok(link)
    }

    fn send(&self, link: &Link, job: &Job) -> Result<(), Lost> {
        let replaces = lock(&self.ids).get(&job.title).copied().unwrap_or(0);
        let call = notify_call(&job.title, &job.text, replaces, link.capabilities, self.on_activate.is_some());
        let reply = link.call(&call)?;
        // An error from the server (gone since, say) is not retried.
        if let (Kind::Return, Some(id)) = (reply.kind, reply.body.first().and_then(Value::as_u32)) {
            let mut ids = lock(&self.ids);
            if ids.len() >= MAX_REMEMBERED && !ids.contains_key(&job.title) {
                ids.clear();
            }
            ids.insert(job.title.clone(), id);
        }
        Ok(())
    }
}

enum Unreachable {
    /// No session bus: the fallback may be used.
    Bus,
    /// A bus, but no notification server on it.
    Server,
}

/// `Notify(app_name s, replaces_id u, app_icon s, summary s, body s,
/// actions as, hints a{sv}, expire_timeout i)`.
fn notify_call(title: &str, text: &str, replaces: u32, capabilities: Capabilities, clickable: bool) -> Message {
    let summary = shorten(&single_line(title), MAX_TITLE_CHARS);
    let body = if !capabilities.body {
        String::new()
    } else if capabilities.markup {
        // The server reads markup: a message must not format itself or break the display.
        escape_markup(&shorten(text.trim(), MAX_TEXT_CHARS))
    } else {
        shorten(text.trim(), MAX_TEXT_CHARS)
    };
    let actions = if clickable && capabilities.actions {
        vec![Value::str("default"), Value::str("Open")]
    } else {
        Vec::new()
    };
    let hints = Value::dict_sv(vec![
        ("desktop-entry", Value::variant(Value::str(APP_ICON))),
        ("category", Value::variant(Value::str("im.received"))),
        ("urgency", Value::variant(Value::Byte(1))),
    ]);
    Message::call(
        SERVICE,
        SERVICE_PATH,
        SERVICE,
        "Notify",
        vec![
            Value::str(APP_NAME),
            Value::U32(replaces),
            Value::str(APP_ICON),
            Value::str(summary),
            Value::str(body),
            Value::array("s", actions),
            hints,
            Value::I32(EXPIRE_MS),
        ],
    )
}

/// The reading half of a link: replies go to the worker, the server's
/// signals are handled here.
struct Reader {
    reader: MessageReader<UnixStream>,
    replies: mpsc::Sender<Message>,
    ids: Ids,
    on_activate: Option<ActivateHook>,
}

impl Reader {
    fn run(mut self) {
        // Ends when the bus goes or the worker shuts the link down; the
        // worker then sees the reply channel closed.
        while let Ok(message) = self.reader.read() {
            match message.kind {
                Kind::Return | Kind::Error => {
                    if self.replies.send(message).is_err() {
                        return;
                    }
                }
                Kind::Signal if message.path.as_deref() == Some(SERVICE_PATH) => self.signal(&message),
                _ => {}
            }
        }
    }

    fn signal(&self, message: &Message) {
        let id = message.body.first().and_then(Value::as_u32);
        let ours = |id: u32| lock(&self.ids).values().any(|&known| known == id);
        match (message.member(), id) {
            ("ActionInvoked", Some(id)) => {
                let key = message.body.get(1).and_then(Value::as_str);
                if key == Some("default") && ours(id) {
                    if let Some(hook) = &self.on_activate {
                        hook();
                    }
                }
            }
            // A closed bubble cannot be replaced: the next one is new.
            ("NotificationClosed", Some(id)) => lock(&self.ids).retain(|_, known| *known != id),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::{scratch_dir, script, scripts, wait_for_lines};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use sx_dbus::testing::FakeBus;

    const ALL: [&str; 4] = ["body", "body-markup", "icon-static", "actions"];

    fn caps(names: &[&str]) -> Vec<Value> {
        vec![Value::array("s", names.iter().map(|name| Value::str(*name)).collect())]
    }

    struct Setup {
        notifier: DesktopNotifier,
        streams: mpsc::Sender<UnixStream>,
        clicks: Arc<AtomicUsize>,
    }

    fn setup(fallback: NotifySend) -> Setup {
        let (streams, incoming) = mpsc::channel::<UnixStream>();
        let incoming = Mutex::new(incoming);
        let connect: Connector =
            Box::new(move || lock(&incoming).try_recv().map_err(|_| io::Error::from(io::ErrorKind::ConnectionRefused)));
        let clicks = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&clicks);
        let hook: ActivateHook = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let notifier = DesktopNotifier::start_with(connect, fallback, Some(hook));
        Setup { notifier, streams, clicks }
    }

    /// Sends a notification over a new connection and accepts it: Hello,
    /// AddMatch and GetCapabilities. The connection is offered before the
    /// notification, so the notifier cannot try to connect first, find
    /// nothing, and leave the bus waiting forever (the old hang).
    fn notify_on_new_bus(setup: &Setup, title: &str, body: &str, capabilities: &[&str]) -> FakeBus {
        let (ours, theirs) = UnixStream::pair().unwrap();
        setup.streams.send(theirs).unwrap();
        setup.notifier.notify(title, body);
        let mut bus = FakeBus::new(ours);
        bus.accept(":1.7");
        let add_match = bus.expect_call("AddMatch");
        assert_eq!(add_match.body[0].as_str(), Some("type='signal',interface='org.freedesktop.Notifications'"));
        bus.reply(&add_match, vec![]);
        let get = bus.expect_call("GetCapabilities");
        assert_eq!((get.destination.as_deref(), get.path.as_deref()), (Some(SERVICE), Some(SERVICE_PATH)));
        bus.reply(&get, caps(capabilities));
        bus
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_notify_call_has_the_spec_shape() {
        let setup = setup(NotifySend::with_tool(None));
        let mut bus = notify_on_new_bus(&setup, "Alice\nSmith", " <b>1 & 2</b> ", &ALL);
        let call = bus.expect_call("Notify");
        assert_eq!(call.signature(), "susssasa{sv}i");
        assert_eq!(call.interface.as_deref(), Some(SERVICE));
        assert_eq!(call.body[0], Value::str("SimpleX Lite"));
        assert_eq!(call.body[1], Value::U32(0));
        assert_eq!(call.body[2], Value::str("simplex-lite"));
        assert_eq!(call.body[3], Value::str("Alice Smith"));
        assert_eq!(call.body[4], Value::str("&lt;b&gt;1 &amp; 2&lt;/b&gt;"));
        assert_eq!(call.body[5], Value::array("s", vec![Value::str("default"), Value::str("Open")]));
        assert_eq!(call.body[7], Value::I32(EXPIRE_MS));
        bus.reply(&call, vec![Value::U32(5)]);
    }

    #[test]
    fn capabilities_decide_body_and_actions() {
        let plain = Capabilities::from_reply(&caps(&["body"]));
        assert_eq!(plain, Capabilities { body: true, markup: false, actions: false });
        let call = notify_call("Bob", "a <b> & c", 0, plain, true);
        assert_eq!(call.body[4], Value::str("a <b> & c"));
        assert_eq!(call.body[5], Value::array("s", vec![]));
        let bare = notify_call("Bob", "secret", 0, Capabilities::default(), true);
        assert_eq!(bare.body[4], Value::str(""));
        // Without a hook (the terminal front end) nothing is offered to click.
        let unclickable = notify_call("Bob", "x", 0, Capabilities::from_reply(&caps(&ALL)), false);
        assert_eq!(unclickable.body[5], Value::array("s", vec![]));
        let long = notify_call(&"я".repeat(500), &"😀".repeat(1000), 0, plain, false);
        assert_eq!(long.body[3].as_str().unwrap().chars().count(), MAX_TITLE_CHARS);
        assert_eq!(long.body[4].as_str().unwrap().chars().count(), MAX_TEXT_CHARS);
    }

    #[test]
    fn one_chat_replaces_its_bubble_until_it_is_closed() {
        let setup = setup(NotifySend::with_tool(None));
        let mut bus = notify_on_new_bus(&setup, "Alice", "1", &ALL);
        let first = bus.expect_call("Notify");
        bus.reply(&first, vec![Value::U32(41)]);
        setup.notifier.notify("Alice", "2");
        let second = bus.expect_call("Notify");
        assert_eq!(second.body[1], Value::U32(41));
        bus.reply(&second, vec![Value::U32(41)]);
        setup.notifier.notify("Bob", "3");
        let other = bus.expect_call("Notify");
        assert_eq!(other.body[1], Value::U32(0));
        bus.reply(&other, vec![Value::U32(42)]);

        bus.send(Message::signal(SERVICE_PATH, SERVICE, "NotificationClosed", vec![Value::U32(41), Value::U32(2)]));
        // The signal and the next call travel on one socket, in order... but
        // the signal is handled on the reading thread: give it a moment.
        thread::sleep(Duration::from_millis(50));
        setup.notifier.notify("Alice", "4");
        let fresh = bus.expect_call("Notify");
        assert_eq!(fresh.body[1], Value::U32(0));
        bus.reply(&fresh, vec![Value::U32(43)]);
    }

    #[test]
    fn a_click_on_our_notification_calls_the_hook() {
        let setup = setup(NotifySend::with_tool(None));
        let mut bus = notify_on_new_bus(&setup, "Alice", "hi", &ALL);
        let call = bus.expect_call("Notify");
        bus.reply(&call, vec![Value::U32(7)]);
        // The number is kept by the sending thread, clicks come in on the
        // reading one: a second notification that replaces 7 shows it is kept.
        setup.notifier.notify("Alice", "hi again");
        let call = bus.expect_call("Notify");
        assert_eq!(call.body[1], Value::U32(7));
        bus.reply(&call, vec![Value::U32(7)]);
        // Someone else's notification, another action, another path: ignored.
        bus.send(Message::signal(SERVICE_PATH, SERVICE, "ActionInvoked", vec![Value::U32(99), Value::str("default")]));
        bus.send(Message::signal(SERVICE_PATH, SERVICE, "ActionInvoked", vec![Value::U32(7), Value::str("other")]));
        bus.send(Message::signal("/elsewhere", SERVICE, "ActionInvoked", vec![Value::U32(7), Value::str("default")]));
        bus.send(Message::signal(SERVICE_PATH, SERVICE, "ActionInvoked", vec![Value::U32(7), Value::str("default")]));
        wait_until("click", || setup.clicks.load(Ordering::SeqCst) == 1);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(setup.clicks.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_lost_bus_is_reconnected_on_the_next_notification() {
        let setup = setup(NotifySend::with_tool(None));
        let mut bus = notify_on_new_bus(&setup, "Alice", "1", &ALL);
        let call = bus.expect_call("Notify");
        bus.reply(&call, vec![Value::U32(3)]);
        bus.close();
        // The next one goes over a new connection, as a new bubble.
        let mut bus = notify_on_new_bus(&setup, "Alice", "2", &["body"]);
        let call = bus.expect_call("Notify");
        assert_eq!(call.body[1], Value::U32(0));
        assert_eq!(call.body[4], Value::str("2"));
        bus.reply(&call, vec![Value::U32(1)]);
    }

    #[test]
    fn no_server_on_the_bus_is_silent_and_a_full_queue_does_not_block() {
        let _scripts = scripts();
        let dir = scratch_dir("notifier-noserver");
        let tool = script(&dir, "notify-send", &format!("printf '%s\\n' \"$@\" >> '{}'", dir.join("calls").display()));
        let setup = setup(NotifySend::with_tool(Some(tool)));
        let (ours, theirs) = UnixStream::pair().unwrap();
        setup.streams.send(theirs).unwrap();
        setup.notifier.notify("Alice", "1");
        let mut bus = FakeBus::new(ours);
        bus.accept(":1.7");
        let add_match = bus.expect_call("AddMatch");
        bus.reply(&add_match, vec![]);
        let get = bus.expect_call("GetCapabilities");
        bus.reply_error(&get, "org.freedesktop.DBus.Error.ServiceUnknown");
        // Nothing reaches the fallback: there is a bus, just no server.
        for n in 0..100 {
            setup.notifier.notify("flood", &n.to_string());
        }
        thread::sleep(Duration::from_millis(100));
        assert!(!dir.join("calls").exists());
    }

    #[test]
    fn without_a_bus_the_fallback_gets_no_content() {
        let _scripts = scripts();
        let dir = scratch_dir("notifier-fallback");
        let tool = script(&dir, "notify-send", &format!("printf '%s\\n' \"$@\" >> '{}'", dir.join("calls").display()));
        let setup = setup(NotifySend::with_tool(Some(tool)));
        setup.notifier.notify("Alice", "the secret text");
        let calls = wait_for_lines(&dir.join("calls"), 4);
        assert_eq!(calls, "--app-name=SimpleX Lite\n--\nSimpleX Lite\nNew message\n");
        drop(setup);
    }

    /// Shows one real notification on this desktop's server. Run by hand:
    /// `cargo test -p sx-platform real_notification -- --ignored`.
    #[test]
    #[ignore]
    fn real_notification() {
        let notifier = DesktopNotifier::start(None);
        notifier.notify("SimpleX Lite test", "SimpleX Lite test");
        thread::sleep(Duration::from_secs(2));
    }
}
