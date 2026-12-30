//! StatusNotifierItem over the session bus, with its menu over
//! `com.canonical.dbusmenu`.
//!
//! One thread owns the connection and sleeps in a blocking read. It answers
//! the calls of the tray host, and matches the replies to its own few calls
//! (RequestName, AddMatch, RegisterStatusNotifierItem) by their serial in a
//! small table, so it never waits for a reply while calls queue up.
//! [`Backend::changed`] runs on other threads and only writes a signal
//! through the shared [`Sender`] (a lock and a write timeout, nothing more).
//!
//! The icon counts as shown only while the StatusNotifierWatcher accepted
//! the item and says that a host (a panel) draws the items: KDE's watcher
//! runs without one too. The watcher coming and going is followed through
//! `NameOwnerChanged`, the hosts through the watcher's signals. A lost bus
//! is retried with [`backoff`].

use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use caute_dbus::{self as dbus, Kind, Message, MessageReader, Sender, Value, BUS_NAME, BUS_PATH};
use crate::model::{self, ItemKind, MenuItem};
use crate::{argb_be_bytes, backoff, Backend, Change, Host, IconLook, Shared, TrayEvent, TrayState};

const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
const PEER: &str = "org.freedesktop.DBus.Peer";

/// The icon sizes offered; hosts pick the nearest to their panel.
const SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];

/// Opens a fresh stream to the bus; tests hand in one end of a socket pair.
type Connector = Box<dyn Fn() -> io::Result<UnixStream> + Send>;

pub(crate) fn start(shared: Arc<Shared>) -> Option<Arc<dyn Backend>> {
    // Without a session bus there is nothing to retry.
    let address = dbus::session_address()?;
    start_with(shared, Box::new(move || dbus::connect(&address)))
}

fn start_with(shared: Arc<Shared>, connect: Connector) -> Option<Arc<dyn Backend>> {
    let item = Arc::new(Item::new(shared));
    let worker = Arc::clone(&item);
    thread::Builder::new().name("caute-tray-sni".into()).spawn(move || worker.run(&connect)).ok()?;
    Some(item)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// The item: what the service thread and the handle share.
struct Item {
    shared: Arc<Shared>,
    /// `org.kde.StatusNotifierItem-<pid>-1`, the name hosts expect.
    name: String,
    stopped: Mutex<bool>,
    wake: Condvar,
    /// The current connection, from the moment it is open, to cut it on stop.
    socket: Mutex<Option<Arc<Sender>>>,
    /// The same once our objects answer calls: signals go there.
    live: Mutex<Option<Arc<Sender>>>,
    /// dbusmenu's layout revision, raised on each menu change.
    revision: AtomicU32,
    /// `IconPixmap` values, without and with the unread mark; the painter
    /// never changes, so each is drawn once.
    /// By unread mark and dark backdrop.
    pixmaps: Mutex<[Option<Value>; 4]>,
}

impl Backend for Item {
    fn changed(&self, change: Change) {
        if change == Change::Menu {
            self.revision.fetch_add(1, Ordering::SeqCst);
        }
        let Some(sender) = lock(&self.live).clone() else { return };
        let signals = match change {
            Change::Icon => vec![
                Message::signal(ITEM_PATH, ITEM_IFACE, "NewIcon", vec![]),
                Message::signal(ITEM_PATH, ITEM_IFACE, "NewAttentionIcon", vec![]),
                Message::signal(ITEM_PATH, ITEM_IFACE, "NewStatus", vec![Value::str(status(&self.shared.state()))]),
            ],
            Change::Tooltip => vec![Message::signal(ITEM_PATH, ITEM_IFACE, "NewToolTip", vec![])],
            Change::Menu => vec![Message::signal(
                MENU_PATH,
                MENU_IFACE,
                "LayoutUpdated",
                vec![Value::U32(self.revision.load(Ordering::SeqCst)), Value::I32(0)],
            )],
            Change::Hosts => Vec::new(),
        };
        for signal in signals {
            // A failed write cut the connection; the service thread reconnects.
            if sender.send(&signal).is_err() {
                return;
            }
        }
    }

    fn stop(&self) {
        *lock(&self.stopped) = true;
        self.wake.notify_all();
        if let Some(socket) = lock(&self.socket).take() {
            socket.shutdown();
        }
    }
}

impl Item {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            name: format!("org.kde.StatusNotifierItem-{}-1", std::process::id()),
            stopped: Mutex::new(false),
            wake: Condvar::new(),
            socket: Mutex::new(None),
            live: Mutex::new(None),
            revision: AtomicU32::new(1),
            pixmaps: Mutex::new([None, None, None, None]),
        }
    }

    fn stopped(&self) -> bool {
        *lock(&self.stopped)
    }

    /// Keeps the connection for [`Backend::stop`]; false when stopped already.
    fn attach(&self, sender: &Arc<Sender>) -> bool {
        // Under the `stopped` lock, so a stop either sees the socket or is seen here.
        let stopped = lock(&self.stopped);
        if *stopped {
            return false;
        }
        *lock(&self.socket) = Some(Arc::clone(sender));
        true
    }

    fn detach(&self) {
        *lock(&self.live) = None;
        if let Some(socket) = lock(&self.socket).take() {
            socket.shutdown();
        }
    }

    /// Waits, unless stopped first; true when stopped.
    fn sleep(&self, pause: Duration) -> bool {
        let deadline = Instant::now() + pause;
        let mut stopped = lock(&self.stopped);
        while !*stopped {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            stopped = self.wake.wait_timeout(stopped, left).unwrap_or_else(|p| p.into_inner()).0;
        }
        true
    }

    fn run(&self, connect: &Connector) {
        let mut attempt = 0;
        while !self.stopped() {
            let served = self.session(connect);
            self.detach();
            self.shared.set_host(Host::Sni, false);
            if served {
                attempt = 0;
            }
            if self.sleep(backoff(attempt)) {
                break;
            }
            attempt = attempt.saturating_add(1);
        }
    }

    /// One connection, until it is lost; true when it got as far as serving.
    fn session(&self, connect: &Connector) -> bool {
        let Ok(stream) = connect() else { return false };
        let Ok(sender) = Sender::new(&stream).map(Arc::new) else { return false };
        if !self.attach(&sender) {
            return false;
        }
        let Ok(connection) = dbus::handshake(stream, Arc::clone(&sender)) else { return false };
        *lock(&self.live) = Some(Arc::clone(&sender));
        let mut link = Link { item: self, sender, pending: HashMap::new(), service: connection.unique_name, registered: false };
        let _ = link.serve(connection.reader);
        true
    }

    fn status(&self) -> &'static str {
        status(&self.shared.state())
    }

    fn pixmap(&self, unread: bool) -> Value {
        let mut cache = lock(&self.pixmaps);
        let look = IconLook { unread, dark_backdrop: self.shared.state().dark };
        cache[usize::from(unread) + 2 * usize::from(look.dark_backdrop)].get_or_insert_with(|| draw_pixmaps(&self.shared, look)).clone()
    }
}

fn status(state: &TrayState) -> &'static str {
    if state.unread > 0 {
        "NeedsAttention"
    } else {
        "Active"
    }
}

/// `a(iiay)`: width, height, ARGB32 big-endian pixels, for each size.
fn draw_pixmaps(shared: &Shared, look: IconLook) -> Value {
    let items = SIZES
        .iter()
        .filter_map(|&side| {
            let pixels = (shared.config.icon)(side, look);
            // A painter that gives the wrong count would make a bad image; leave that size out.
            (pixels.len() == (side * side) as usize).then(|| {
                Value::Struct(vec![Value::I32(side as i32), Value::I32(side as i32), Value::Bytes(argb_be_bytes(&pixels))])
            })
        })
        .collect();
    Value::array("(iiay)", items)
}

/// Our own calls whose replies matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    RequestName,
    Register,
    /// Whether a host is there.
    Host,
    /// AddMatch: an error would only mean the watcher is not followed.
    Ignore,
}

/// An error reply.
#[derive(Debug)]
struct Fault {
    name: &'static str,
    text: String,
}

impl Fault {
    fn new(name: &'static str, text: impl Into<String>) -> Self {
        Self { name, text: text.into() }
    }

    fn unknown_method(call: &Message) -> Self {
        Self::new(
            "org.freedesktop.DBus.Error.UnknownMethod",
            format!("no method {} of {} on {}", call.member(), call.interface.as_deref().unwrap_or("?"), call.path.as_deref().unwrap_or("?")),
        )
    }

    fn invalid_args(expected: &str) -> Self {
        Self::new("org.freedesktop.DBus.Error.InvalidArgs", format!("expected arguments {expected}"))
    }
}

type Answer = Result<Vec<Value>, Fault>;

/// The service thread's side of one connection.
struct Link<'a> {
    item: &'a Item,
    sender: Arc<Sender>,
    pending: HashMap<u32, Pending>,
    /// The name given to the watcher: ours when we own it, else the unique one.
    service: String,
    /// The watcher that is there now accepted the item.
    registered: bool,
}

impl Link<'_> {
    fn call(&mut self, message: Message, what: Pending) -> io::Result<()> {
        let serial = self.sender.send(&message)?;
        self.pending.insert(serial, what);
        Ok(())
    }

    fn serve(&mut self, mut reader: MessageReader<UnixStream>) -> io::Result<()> {
        // DO_NOT_QUEUE: if the name is taken, the unique name serves as well.
        self.call(Message::call(BUS_NAME, BUS_PATH, BUS_NAME, "RequestName", vec![Value::str(self.item.name.as_str()), Value::U32(4)]), Pending::RequestName)?;
        let rule = format!("type='signal',sender='{BUS_NAME}',interface='{BUS_NAME}',member='NameOwnerChanged',arg0='{WATCHER}'");
        self.call(Message::call(BUS_NAME, BUS_PATH, BUS_NAME, "AddMatch", vec![Value::str(rule)]), Pending::Ignore)?;
        let rule = format!("type='signal',sender='{WATCHER}',interface='{WATCHER}'");
        self.call(Message::call(BUS_NAME, BUS_PATH, BUS_NAME, "AddMatch", vec![Value::str(rule)]), Pending::Ignore)?;
        loop {
            let message = reader.read()?;
            match message.kind {
                Kind::Call => self.answer(&message)?,
                Kind::Return | Kind::Error => {
                    if let Some(what) = message.reply_serial.and_then(|serial| self.pending.remove(&serial)) {
                        self.settle(what, &message)?;
                    }
                }
                Kind::Signal => self.signal(&message)?,
            }
        }
    }

    fn register(&mut self) -> io::Result<()> {
        let call = Message::call(WATCHER, WATCHER_PATH, WATCHER, "RegisterStatusNotifierItem", vec![Value::str(self.service.as_str())]);
        self.call(call, Pending::Register)
    }

    fn ask_for_host(&mut self) -> io::Result<()> {
        let body = vec![Value::str(WATCHER), Value::str("IsStatusNotifierHostRegistered")];
        self.call(Message::call(WATCHER, WATCHER_PATH, PROPERTIES, "Get", body), Pending::Host)
    }

    fn settle(&mut self, what: Pending, reply: &Message) -> io::Result<()> {
        let ok = reply.kind == Kind::Return;
        match what {
            Pending::RequestName => {
                // 1: primary owner, 4: owned already.
                if ok && matches!(reply.body.first(), Some(Value::U32(1 | 4))) {
                    self.service = self.item.name.clone();
                }
                self.register()
            }
            Pending::Register => {
                self.registered = ok;
                if ok {
                    return self.ask_for_host();
                }
                self.item.shared.set_host(Host::Sni, false);
                Ok(())
            }
            Pending::Host => {
                // A watcher without this property is taken to have a host.
                let host = !matches!(reply.body.first(), Some(Value::Variant(value)) if **value == Value::Bool(false));
                self.item.shared.set_host(Host::Sni, self.registered && host);
                Ok(())
            }
            Pending::Ignore => Ok(()),
        }
    }

    fn signal(&mut self, signal: &Message) -> io::Result<()> {
        // One host of several may have left: the watcher knows what remains.
        let hosts = matches!(signal.member(), "StatusNotifierHostRegistered" | "StatusNotifierHostUnregistered");
        if hosts && signal.interface.as_deref() == Some(WATCHER) {
            return if self.registered { self.ask_for_host() } else { Ok(()) };
        }
        if signal.sender.as_deref() != Some(BUS_NAME) || signal.member() != "NameOwnerChanged" {
            return Ok(());
        }
        let [Value::Str(name), Value::Str(_), Value::Str(owner)] = signal.body.as_slice() else { return Ok(()) };
        if name != WATCHER {
            return Ok(());
        }
        self.registered = false;
        if owner.is_empty() {
            self.item.shared.set_host(Host::Sni, false);
            Ok(())
        } else {
            // A new watcher knows nothing of us.
            self.register()
        }
    }

    fn answer(&mut self, call: &Message) -> io::Result<()> {
        let mut events = Vec::new();
        let answer = self.dispatch(call, &mut events);
        if call.wants_reply() {
            let reply = match answer {
                Ok(body) => Message::method_return(call, body),
                Err(fault) => Message::error(call, fault.name, &fault.text),
            };
            self.sender.send(&reply)?;
        }
        // After the reply: the program may react by stopping the tray.
        for event in events {
            self.item.shared.emit(event);
        }
        Ok(())
    }

    fn dispatch(&self, call: &Message, events: &mut Vec<TrayEvent>) -> Answer {
        let path = call.path.as_deref().unwrap_or("");
        let interface = call.interface.as_deref();
        match (interface, call.member()) {
            (Some(PEER) | None, "Ping") => Ok(Vec::new()),
            (Some(PEER), "GetMachineId") => std::fs::read_to_string("/etc/machine-id")
                .map(|id| vec![Value::str(id.trim())])
                .map_err(|_| Fault::new("org.freedesktop.DBus.Error.Failed", "no machine id")),
            (Some(INTROSPECTABLE) | None, "Introspect") => introspect(path)
                .map(|xml| vec![Value::str(xml)])
                .ok_or_else(|| Fault::new("org.freedesktop.DBus.Error.UnknownObject", format!("no object {path}"))),
            (Some(PROPERTIES), member) => self.properties(path, member, call),
            _ => match path {
                ITEM_PATH if matches!(interface, Some(ITEM_IFACE) | None) => self.item_method(call, events),
                MENU_PATH if matches!(interface, Some(MENU_IFACE) | None) => self.menu_method(call, events),
                _ => Err(Fault::unknown_method(call)),
            },
        }
    }

    fn item_method(&self, call: &Message, events: &mut Vec<TrayEvent>) -> Answer {
        match (call.member(), call.signature().as_str()) {
            ("Activate" | "SecondaryActivate", "ii") => {
                events.push(TrayEvent::Activate);
                Ok(Vec::new())
            }
            // The host shows the dbusmenu itself.
            ("ContextMenu", "ii") | ("Scroll", "is") => Ok(Vec::new()),
            ("Activate" | "SecondaryActivate" | "ContextMenu", _) => Err(Fault::invalid_args("ii")),
            ("Scroll", _) => Err(Fault::invalid_args("is")),
            _ => Err(Fault::unknown_method(call)),
        }
    }

    fn menu_method(&self, call: &Message, events: &mut Vec<TrayEvent>) -> Answer {
        let state = self.item.shared.state();
        let items = model::menu(&state);
        let body = call.body.as_slice();
        match (call.member(), call.signature().as_str()) {
            ("GetLayout", "iias") => {
                let (Some(parent), Some(depth)) = (body[0].as_i32(), body[1].as_i32()) else { return Err(Fault::invalid_args("iias")) };
                let names = strings(&body[2]);
                let layout = if parent == 0 {
                    let children = if depth == 0 {
                        Vec::new()
                    } else {
                        items.iter().map(|item| Value::variant(node(item.id, item_properties(item), &names, Vec::new()))).collect()
                    };
                    node(0, root_properties(), &names, children)
                } else {
                    let item = items.iter().find(|item| item.id == parent).ok_or_else(|| no_item(parent))?;
                    node(item.id, item_properties(item), &names, Vec::new())
                };
                Ok(vec![Value::U32(self.item.revision.load(Ordering::SeqCst)), layout])
            }
            ("GetGroupProperties", "aias") => {
                let ids: Vec<i32> = body[0].items().unwrap_or_default().iter().filter_map(Value::as_i32).collect();
                let names = strings(&body[1]);
                let mut all = vec![(0, root_properties())];
                all.extend(items.iter().map(|item| (item.id, item_properties(item))));
                let found = all
                    .into_iter()
                    .filter(|(id, _)| ids.is_empty() || ids.contains(id))
                    .map(|(id, properties)| Value::Struct(vec![Value::I32(id), filtered(properties, &names)]))
                    .collect();
                Ok(vec![Value::array("(ia{sv})", found)])
            }
            ("GetProperty", "is") => {
                let (Some(id), Some(name)) = (body[0].as_i32(), body[1].as_str()) else { return Err(Fault::invalid_args("is")) };
                let properties = if id == 0 {
                    root_properties()
                } else {
                    item_properties(items.iter().find(|item| item.id == id).ok_or_else(|| no_item(id))?)
                };
                let value = properties.into_iter().find(|(key, _)| *key == name).map(|(_, value)| value);
                value.map(|value| vec![Value::variant(value)]).ok_or_else(|| Fault::invalid_args("a known property"))
            }
            ("Event", "isvu") => {
                if let (Some(id), Some(kind)) = (body[0].as_i32(), body[1].as_str()) {
                    events.extend(clicked(&state, id, kind));
                }
                Ok(Vec::new())
            }
            ("EventGroup", "a(isvu)") => {
                for event in body[0].items().unwrap_or_default() {
                    if let Value::Struct(fields) = event {
                        if let (Some(id), Some(kind)) = (fields[0].as_i32(), fields[1].as_str()) {
                            events.extend(clicked(&state, id, kind));
                        }
                    }
                }
                Ok(vec![Value::array("i", Vec::new())])
            }
            // The menu is always ready: nothing to update before showing it.
            ("AboutToShow", "i") => Ok(vec![Value::Bool(false)]),
            ("AboutToShowGroup", "ai") => Ok(vec![Value::array("i", Vec::new()), Value::array("i", Vec::new())]),
            ("GetLayout", _) => Err(Fault::invalid_args("iias")),
            ("GetGroupProperties", _) => Err(Fault::invalid_args("aias")),
            ("GetProperty", _) => Err(Fault::invalid_args("is")),
            ("Event", _) => Err(Fault::invalid_args("isvu")),
            ("EventGroup", _) => Err(Fault::invalid_args("a(isvu)")),
            ("AboutToShow", _) => Err(Fault::invalid_args("i")),
            ("AboutToShowGroup", _) => Err(Fault::invalid_args("ai")),
            _ => Err(Fault::unknown_method(call)),
        }
    }

    fn properties(&self, path: &str, member: &str, call: &Message) -> Answer {
        let (own, all) = match path {
            ITEM_PATH => (ITEM_IFACE, self.item_properties()),
            MENU_PATH => (MENU_IFACE, menu_properties()),
            _ => return Err(Fault::new("org.freedesktop.DBus.Error.UnknownObject", format!("no object {path}"))),
        };
        let body = call.body.as_slice();
        let interface = body.first().and_then(Value::as_str).unwrap_or("");
        if !interface.is_empty() && interface != own {
            return Err(Fault::new("org.freedesktop.DBus.Error.UnknownInterface", format!("no interface {interface}")));
        }
        match (member, call.signature().as_str()) {
            ("Get", "ss") => {
                let name = body[1].as_str().unwrap_or("");
                all.into_iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| vec![Value::variant(value)])
                    .ok_or_else(|| Fault::new("org.freedesktop.DBus.Error.UnknownProperty", format!("no property {name}")))
            }
            ("GetAll", "s") => Ok(vec![Value::dict_sv(all)]),
            ("Set", "ssv") => Err(Fault::new("org.freedesktop.DBus.Error.PropertyReadOnly", "the properties are read-only")),
            ("Get", _) => Err(Fault::invalid_args("ss")),
            ("GetAll", _) => Err(Fault::invalid_args("s")),
            ("Set", _) => Err(Fault::invalid_args("ssv")),
            _ => Err(Fault::unknown_method(call)),
        }
    }

    fn item_properties(&self) -> Vec<(&'static str, Value)> {
        let shared = &self.item.shared;
        let state = shared.state();
        let config = &shared.config;
        let unread = state.unread > 0;
        // A host prefers a themed icon name to the pixels; with unread
        // items the name is left out so the marked pixels show.
        let icon_name = if unread { "" } else { config.icon_name.as_str() };
        vec![
            ("Category", Value::str("ApplicationStatus")),
            ("Id", Value::str(config.id.as_str())),
            ("Title", Value::str(config.title.as_str())),
            ("Status", Value::str(self.item.status())),
            ("WindowId", Value::I32(0)),
            ("IconName", Value::str(icon_name)),
            ("IconPixmap", self.item.pixmap(unread)),
            ("AttentionIconName", Value::str("")),
            ("AttentionIconPixmap", self.item.pixmap(true)),
            ("OverlayIconName", Value::str("")),
            ("OverlayIconPixmap", Value::array("(iiay)", Vec::new())),
            (
                "ToolTip",
                Value::Struct(vec![
                    Value::str(config.icon_name.as_str()),
                    Value::array("(iiay)", Vec::new()),
                    Value::str(config.title.as_str()),
                    Value::str(state.tooltip),
                ]),
            ),
            ("ItemIsMenu", Value::Bool(false)),
            ("Menu", Value::Path(MENU_PATH.into())),
        ]
    }
}

fn clicked(state: &TrayState, id: i32, kind: &str) -> Option<TrayEvent> {
    (kind == "clicked").then(|| model::action_of(state, id)).flatten()
}

fn no_item(id: i32) -> Fault {
    Fault::new("org.freedesktop.DBus.Error.InvalidArgs", format!("no menu item {id}"))
}

fn strings(value: &Value) -> Vec<String> {
    value.items().unwrap_or_default().iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn menu_properties() -> Vec<(&'static str, Value)> {
    vec![
        ("Version", Value::U32(3)),
        ("TextDirection", Value::str("ltr")),
        ("Status", Value::str("normal")),
        ("IconThemePath", Value::array("s", Vec::new())),
    ]
}

fn root_properties() -> Vec<(&'static str, Value)> {
    vec![("children-display", Value::str("submenu"))]
}

fn item_properties(item: &MenuItem) -> Vec<(&'static str, Value)> {
    let mut properties = vec![("visible", Value::Bool(true))];
    match item.kind {
        ItemKind::Separator => properties.push(("type", Value::str("separator"))),
        ItemKind::Normal | ItemKind::Check(_) => {
            properties.push(("label", Value::str(item.label.as_str())));
            properties.push(("enabled", Value::Bool(item.enabled)));
        }
    }
    if let ItemKind::Check(checked) = item.kind {
        properties.push(("toggle-type", Value::str("checkmark")));
        properties.push(("toggle-state", Value::I32(i32::from(checked))));
    }
    properties
}

/// `a{sv}` of the properties asked for (all when none are named).
fn filtered(properties: Vec<(&'static str, Value)>, names: &[String]) -> Value {
    Value::dict_sv(properties.into_iter().filter(|(key, _)| names.is_empty() || names.iter().any(|name| name == key)).collect())
}

/// `(ia{sv}av)`: one menu node.
fn node(id: i32, properties: Vec<(&'static str, Value)>, names: &[String], children: Vec<Value>) -> Value {
    Value::Struct(vec![Value::I32(id), filtered(properties, names), Value::array("v", children)])
}

const INTROSPECT_HEAD: &str = "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\"\n \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n<node>\n";

const STANDARD_INTERFACES: &str = r#"  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Peer">
    <method name="Ping"/>
    <method name="GetMachineId"><arg name="id" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="name" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="values" type="a{sv}" direction="out"/></method>
    <method name="Set"><arg name="interface" type="s" direction="in"/><arg name="name" type="s" direction="in"/><arg name="value" type="v" direction="in"/></method>
    <signal name="PropertiesChanged"><arg name="interface" type="s"/><arg name="changed" type="a{sv}"/><arg name="invalidated" type="as"/></signal>
  </interface>
"#;

// Property changes are told by the protocols' own signals, not PropertiesChanged.
const ITEM_INTERFACE: &str = r#"  <interface name="org.kde.StatusNotifierItem">
    <annotation name="org.freedesktop.DBus.Property.EmitsChangedSignal" value="false"/>
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <signal name="NewIcon"/>
    <signal name="NewAttentionIcon"/>
    <signal name="NewOverlayIcon"/>
    <signal name="NewToolTip"/>
    <signal name="NewTitle"/>
    <signal name="NewStatus"><arg name="status" type="s"/></signal>
  </interface>
</node>
"#;

const MENU_INTERFACE: &str = r#"  <interface name="com.canonical.dbusmenu">
    <annotation name="org.freedesktop.DBus.Property.EmitsChangedSignal" value="false"/>
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
    <method name="GetLayout"><arg name="parentId" type="i" direction="in"/><arg name="recursionDepth" type="i" direction="in"/><arg name="propertyNames" type="as" direction="in"/><arg name="revision" type="u" direction="out"/><arg name="layout" type="(ia{sv}av)" direction="out"/></method>
    <method name="GetGroupProperties"><arg name="ids" type="ai" direction="in"/><arg name="propertyNames" type="as" direction="in"/><arg name="properties" type="a(ia{sv})" direction="out"/></method>
    <method name="GetProperty"><arg name="id" type="i" direction="in"/><arg name="name" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="Event"><arg name="id" type="i" direction="in"/><arg name="eventId" type="s" direction="in"/><arg name="data" type="v" direction="in"/><arg name="timestamp" type="u" direction="in"/></method>
    <method name="EventGroup"><arg name="events" type="a(isvu)" direction="in"/><arg name="idErrors" type="ai" direction="out"/></method>
    <method name="AboutToShow"><arg name="id" type="i" direction="in"/><arg name="needUpdate" type="b" direction="out"/></method>
    <method name="AboutToShowGroup"><arg name="ids" type="ai" direction="in"/><arg name="updatesNeeded" type="ai" direction="out"/><arg name="idErrors" type="ai" direction="out"/></method>
    <signal name="ItemsPropertiesUpdated"><arg name="updatedProps" type="a(ia{sv})"/><arg name="removedProps" type="a(ias)"/></signal>
    <signal name="LayoutUpdated"><arg name="revision" type="u"/><arg name="parent" type="i"/></signal>
    <signal name="ItemActivationRequested"><arg name="id" type="i"/><arg name="timestamp" type="u"/></signal>
  </interface>
</node>
"#;

/// The introspection XML of a path, or `None` when nothing is there.
fn introspect(path: &str) -> Option<String> {
    let body = match path {
        "/" => "  <node name=\"StatusNotifierItem\"/>\n  <node name=\"MenuBar\"/>\n</node>\n".to_owned(),
        ITEM_PATH => format!("{STANDARD_INTERFACES}{ITEM_INTERFACE}"),
        MENU_PATH => format!("{STANDARD_INTERFACES}{MENU_INTERFACE}"),
        _ => return None,
    };
    Some(format!("{INTROSPECT_HEAD}{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ITEM_CLOSE_TO_TRAY, ITEM_QUIT, ITEM_UNREAD, ITEM_WINDOW};
    use crate::TrayConfig;
    use std::io::Write;
    use std::sync::mpsc;

    fn config() -> TrayConfig {
        TrayConfig {
            id: "caute-test".into(),
            title: "Test".into(),
            icon_name: "caute-test".into(),
            icon: Arc::new(|side, look: IconLook| vec![if look.unread { 0xFFFF_0000 } else { 0xFF00_00FF }; (side * side) as usize]),
        }
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The bus daemon's side of a socket pair, enough to drive the item.
    struct FakeBus {
        stream: UnixStream,
        reader: MessageReader<UnixStream>,
        serial: u32,
        signals: Vec<Message>,
    }

    impl FakeBus {
        fn new(stream: UnixStream) -> Self {
            let reader = MessageReader::new(stream.try_clone().unwrap());
            Self { stream, reader, serial: 100, signals: Vec::new() }
        }

        fn accept_auth(&mut self) {
            assert!(self.reader.read_line().unwrap().starts_with("\0AUTH EXTERNAL "));
            self.stream.write_all(b"OK 0123456789abcdef\r\n").unwrap();
            assert_eq!(self.reader.read_line().unwrap(), "BEGIN");
        }

        fn send(&mut self, mut message: Message) -> u32 {
            message.sender.get_or_insert_with(|| BUS_NAME.to_owned());
            self.serial += 1;
            self.stream.write_all(&message.encode(self.serial)).unwrap();
            self.serial
        }

        /// The next message must be a call of `member`.
        fn expect_call(&mut self, member: &str) -> Message {
            let mut message = self.reader.read().unwrap();
            assert_eq!((message.kind, message.member()), (Kind::Call, member));
            message.sender = Some(":1.7".into());
            message
        }

        fn reply(&mut self, call: &Message, body: Vec<Value>) {
            self.send(Message::method_return(call, body));
        }

        /// Answers the item's question whether a host draws the icons.
        fn answer_host(&mut self, registered: bool) {
            let get = self.expect_call("Get");
            assert_eq!(get.body, [Value::str(WATCHER), Value::str("IsStatusNotifierHostRegistered")]);
            self.reply(&get, vec![Value::variant(Value::Bool(registered))]);
        }

        /// Calls the item as a host would and gives the reply.
        fn call(&mut self, path: &str, interface: &str, member: &str, body: Vec<Value>) -> Message {
            let mut call = Message::call(":1.7", path, interface, member, body);
            call.sender = Some(":1.99".into());
            let serial = self.send(call);
            loop {
                let message = self.reader.read().unwrap();
                if message.reply_serial == Some(serial) {
                    return message;
                }
                assert_eq!(message.kind, Kind::Signal, "unexpected {message:?}");
                self.signals.push(message);
            }
        }

        fn get(&mut self, path: &str, interface: &str, name: &str) -> Value {
            let reply = self.call(path, PROPERTIES, "Get", vec![Value::str(interface), Value::str(name)]);
            match reply.body.as_slice() {
                [Value::Variant(value)] => *value.clone(),
                other => panic!("Get {name}: {other:?}"),
            }
        }

        fn expect_signal(&mut self, member: &str) -> Message {
            if let Some(at) = self.signals.iter().position(|signal| signal.member() == member) {
                return self.signals.remove(at);
            }
            let message = self.reader.read().unwrap();
            assert_eq!((message.kind, message.member()), (Kind::Signal, member));
            message
        }
    }

    fn dict_get<'a>(dict: &'a Value, name: &str) -> Option<&'a Value> {
        dict.items()?.iter().find_map(|entry| match entry {
            Value::Entry(key, value) if key.as_str() == Some(name) => match value.as_ref() {
                Value::Variant(inner) => Some(inner.as_ref()),
                _ => None,
            },
            _ => None,
        })
    }

    struct Setup {
        shared: Arc<Shared>,
        events: Arc<Mutex<Vec<TrayEvent>>>,
        item: Arc<dyn Backend>,
        streams: mpsc::Sender<UnixStream>,
    }

    fn setup() -> Setup {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let shared = Arc::new(Shared::new(config(), move |event| sink.lock().unwrap().push(event)));
        let (streams, incoming) = mpsc::channel::<UnixStream>();
        let incoming = Mutex::new(incoming);
        let connect: Connector = Box::new(move || {
            lock(&incoming).try_recv().map_err(|_| io::Error::from(io::ErrorKind::ConnectionRefused))
        });
        let item = start_with(Arc::clone(&shared), connect).unwrap();
        Setup { shared, events, item, streams }
    }

    /// Hello, RequestName and AddMatch, as the bus answers them.
    fn open(setup: &Setup) -> FakeBus {
        let (ours, theirs) = UnixStream::pair().unwrap();
        setup.streams.send(theirs).unwrap();
        let mut bus = FakeBus::new(ours);
        bus.accept_auth();
        let hello = bus.expect_call("Hello");
        bus.reply(&hello, vec![Value::str(":1.7")]);
        let request = bus.expect_call("RequestName");
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        assert_eq!(request.body, [Value::str(name.as_str()), Value::U32(4)]);
        let add_match = bus.expect_call("AddMatch");
        assert!(add_match.body[0].as_str().unwrap().contains("arg0='org.kde.StatusNotifierWatcher'"));
        bus.reply(&request, vec![Value::U32(1)]);
        bus.reply(&add_match, vec![]);
        let add_match = bus.expect_call("AddMatch");
        assert!(add_match.body[0].as_str().unwrap().contains("sender='org.kde.StatusNotifierWatcher'"));
        bus.reply(&add_match, vec![]);
        bus
    }

    #[test]
    fn a_whole_conversation_with_the_bus() {
        let setup = setup();
        *lock(&setup.shared.state) = TrayState { unread: 0, tooltip: "3 chats".into(), window_visible: true, close_to_tray: true, dark: false };
        let mut bus = open(&setup);
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());

        // No watcher yet: the item is not shown.
        let register = bus.expect_call("RegisterStatusNotifierItem");
        assert_eq!(register.destination.as_deref(), Some(WATCHER));
        assert_eq!(register.body, [Value::str(name.as_str())]);
        bus.send(Message::error(&register, "org.freedesktop.DBus.Error.ServiceUnknown", "none"));
        // Then one appears: the item registers again and is shown.
        bus.send(Message::signal(BUS_PATH, BUS_NAME, "NameOwnerChanged", vec![Value::str(WATCHER), Value::str(""), Value::str(":1.3")]));
        let register = bus.expect_call("RegisterStatusNotifierItem");
        assert!(!setup.shared.sni_shown());
        bus.reply(&register, vec![]);
        bus.answer_host(true);
        wait_until("shown", || setup.shared.sni_shown());

        let all = bus.call(ITEM_PATH, PROPERTIES, "GetAll", vec![Value::str(ITEM_IFACE)]);
        let dict = &all.body[0];
        assert_eq!(dict_get(dict, "Status"), Some(&Value::str("Active")));
        assert_eq!(dict_get(dict, "Category"), Some(&Value::str("ApplicationStatus")));
        assert_eq!(dict_get(dict, "Id"), Some(&Value::str("caute-test")));
        assert_eq!(dict_get(dict, "IconName"), Some(&Value::str("caute-test")));
        assert_eq!(dict_get(dict, "Menu"), Some(&Value::Path(MENU_PATH.into())));
        assert_eq!(dict_get(dict, "ItemIsMenu"), Some(&Value::Bool(false)));
        let tooltip = dict_get(dict, "ToolTip").unwrap();
        assert_eq!(tooltip.signature(), "(sa(iiay)ss)");
        assert_eq!(tooltip, &Value::Struct(vec![Value::str("caute-test"), Value::array("(iiay)", vec![]), Value::str("Test"), Value::str("3 chats")]));

        let pixmaps = bus.get(ITEM_PATH, ITEM_IFACE, "IconPixmap");
        let sizes = pixmaps.items().unwrap();
        assert_eq!(sizes.len(), SIZES.len());
        assert_eq!(sizes[0], Value::Struct(vec![Value::I32(16), Value::I32(16), Value::Bytes([0xFF, 0, 0, 0xFF].repeat(256))]));
        let attention = bus.get(ITEM_PATH, ITEM_IFACE, "AttentionIconPixmap");
        assert_eq!(attention.items().unwrap()[0], Value::Struct(vec![Value::I32(16), Value::I32(16), Value::Bytes([0xFF, 0xFF, 0, 0].repeat(256))]));
        let unknown = bus.call(ITEM_PATH, PROPERTIES, "Get", vec![Value::str(ITEM_IFACE), Value::str("Nope")]);
        assert_eq!(unknown.error_name.as_deref(), Some("org.freedesktop.DBus.Error.UnknownProperty"));
        let set = bus.call(ITEM_PATH, PROPERTIES, "Set", vec![Value::str(ITEM_IFACE), Value::str("Id"), Value::variant(Value::str("x"))]);
        assert_eq!(set.kind, Kind::Error);
        assert_eq!(bus.get(MENU_PATH, MENU_IFACE, "Version"), Value::U32(3));

        let layout = bus.call(MENU_PATH, MENU_IFACE, "GetLayout", vec![Value::I32(0), Value::I32(-1), Value::array("s", vec![])]);
        assert_eq!(layout.signature(), "u(ia{sv}av)");
        let Value::Struct(root) = &layout.body[1] else { panic!("layout {layout:?}") };
        assert_eq!(root[0], Value::I32(0));
        assert_eq!(dict_get(&root[1], "children-display"), Some(&Value::str("submenu")));
        let children = root[2].items().unwrap();
        assert_eq!(children.len(), 6);
        let child = |n: usize| match &children[n] {
            Value::Variant(inner) => match inner.as_ref() {
                Value::Struct(fields) => fields.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        assert_eq!(child(0)[0], Value::I32(ITEM_WINDOW));
        assert_eq!(dict_get(&child(0)[1], "label"), Some(&Value::str("Hide window")));
        assert_eq!(dict_get(&child(1)[1], "enabled"), Some(&Value::Bool(false)));
        assert_eq!(dict_get(&child(2)[1], "type"), Some(&Value::str("separator")));
        assert_eq!(dict_get(&child(3)[1], "toggle-type"), Some(&Value::str("checkmark")));
        assert_eq!(dict_get(&child(3)[1], "toggle-state"), Some(&Value::I32(1)));
        assert_eq!(dict_get(&child(5)[1], "label"), Some(&Value::str("Quit")));

        let group = bus.call(MENU_PATH, MENU_IFACE, "GetGroupProperties", vec![Value::array("i", vec![Value::I32(ITEM_UNREAD)]), Value::array("s", vec![Value::str("label")])]);
        assert_eq!(
            group.body,
            [Value::array("(ia{sv})", vec![Value::Struct(vec![Value::I32(ITEM_UNREAD), Value::dict_sv(vec![("label", Value::str("No unread messages"))])])])]
        );
        let property = bus.call(MENU_PATH, MENU_IFACE, "GetProperty", vec![Value::I32(ITEM_QUIT), Value::str("label")]);
        assert_eq!(property.body, [Value::variant(Value::str("Quit"))]);
        let show = bus.call(MENU_PATH, MENU_IFACE, "AboutToShow", vec![Value::I32(0)]);
        assert_eq!(show.body, [Value::Bool(false)]);

        let event = vec![Value::I32(ITEM_QUIT), Value::str("clicked"), Value::variant(Value::str("")), Value::U32(0)];
        assert_eq!(bus.call(MENU_PATH, MENU_IFACE, "Event", event).kind, Kind::Return);
        wait_until("quit", || setup.events.lock().unwrap().contains(&TrayEvent::Quit));
        let group = Value::array(
            "(isvu)",
            vec![Value::Struct(vec![Value::I32(ITEM_CLOSE_TO_TRAY), Value::str("clicked"), Value::variant(Value::I32(0)), Value::U32(0)])],
        );
        assert_eq!(bus.call(MENU_PATH, MENU_IFACE, "EventGroup", vec![group]).body, [Value::array("i", vec![])]);
        wait_until("toggle", || setup.events.lock().unwrap().contains(&TrayEvent::ToggleCloseToTray));
        assert_eq!(bus.call(ITEM_PATH, ITEM_IFACE, "Activate", vec![Value::I32(0), Value::I32(0)]).kind, Kind::Return);
        wait_until("activate", || setup.events.lock().unwrap().contains(&TrayEvent::Activate));
        assert_eq!(*setup.events.lock().unwrap(), [TrayEvent::Available(true), TrayEvent::Quit, TrayEvent::ToggleCloseToTray, TrayEvent::Activate]);

        // Wrong calls get errors, never silence.
        let wrong = bus.call(ITEM_PATH, ITEM_IFACE, "Explode", vec![]);
        assert_eq!(wrong.error_name.as_deref(), Some("org.freedesktop.DBus.Error.UnknownMethod"));
        let wrong = bus.call(ITEM_PATH, ITEM_IFACE, "Activate", vec![Value::str("x")]);
        assert_eq!(wrong.error_name.as_deref(), Some("org.freedesktop.DBus.Error.InvalidArgs"));
        let wrong = bus.call("/elsewhere", PROPERTIES, "GetAll", vec![Value::str("")]);
        assert_eq!(wrong.kind, Kind::Error);
        assert_eq!(bus.call(ITEM_PATH, PEER, "Ping", vec![]).kind, Kind::Return);
        let xml = bus.call(MENU_PATH, INTROSPECTABLE, "Introspect", vec![]);
        assert!(xml.body[0].as_str().unwrap().contains("<interface name=\"com.canonical.dbusmenu\">"));

        // Changes become signals.
        setup.item.changed(Change::Menu);
        let updated = bus.expect_signal("LayoutUpdated");
        assert_eq!(updated.path.as_deref(), Some(MENU_PATH));
        let Value::U32(revision) = updated.body[0] else { panic!("{updated:?}") };
        let layout = bus.call(MENU_PATH, MENU_IFACE, "GetLayout", vec![Value::I32(0), Value::I32(0), Value::array("s", vec![])]);
        assert_eq!(layout.body[0], Value::U32(revision));
        lock(&setup.shared.state).unread = 2;
        setup.item.changed(Change::Icon);
        bus.expect_signal("NewIcon");
        bus.expect_signal("NewAttentionIcon");
        assert_eq!(bus.expect_signal("NewStatus").body, [Value::str("NeedsAttention")]);
        assert_eq!(bus.get(ITEM_PATH, ITEM_IFACE, "IconName"), Value::str(""));
        setup.item.changed(Change::Tooltip);
        bus.expect_signal("NewToolTip");

        // The watcher leaving hides the icon; its return registers again.
        bus.send(Message::signal(BUS_PATH, BUS_NAME, "NameOwnerChanged", vec![Value::str(WATCHER), Value::str(":1.3"), Value::str("")]));
        wait_until("hidden", || !setup.shared.sni_shown());
        bus.send(Message::signal(BUS_PATH, BUS_NAME, "NameOwnerChanged", vec![Value::str(WATCHER), Value::str(""), Value::str(":1.4")]));
        let register = bus.expect_call("RegisterStatusNotifierItem");
        bus.reply(&register, vec![]);
        bus.answer_host(true);
        wait_until("shown again", || setup.shared.sni_shown());

        // The bus going away hides it too.
        drop(bus);
        wait_until("bus lost", || !setup.shared.sni_shown());
        setup.item.stop();
    }

    /// review: the window hid into a tray that nothing draws.
    #[test]
    fn a_watcher_without_a_host_does_not_show_the_item() {
        let setup = setup();
        let mut bus = open(&setup);
        let register = bus.expect_call("RegisterStatusNotifierItem");
        bus.reply(&register, vec![]);
        thread::sleep(Duration::from_millis(100));
        assert!(!setup.shared.sni_shown(), "registered, but no panel draws the icon");
        bus.answer_host(false);
        // A panel starts: now it is drawn; it goes: no longer.
        let host = |member: &str| Message { sender: Some(":1.3".into()), ..Message::signal(WATCHER_PATH, WATCHER, member, vec![]) };
        bus.send(host("StatusNotifierHostRegistered"));
        assert!(!setup.shared.sni_shown());
        bus.answer_host(true);
        wait_until("shown", || setup.shared.sni_shown());
        bus.send(host("StatusNotifierHostUnregistered"));
        bus.answer_host(false);
        wait_until("hidden", || !setup.shared.sni_shown());
        // A watcher that cannot say is believed to have a host, as most do.
        bus.send(host("StatusNotifierHostRegistered"));
        let get = bus.expect_call("Get");
        bus.send(Message::error(&get, "org.freedesktop.DBus.Error.UnknownProperty", "none"));
        wait_until("shown without an answer", || setup.shared.sni_shown());
        // An answer that comes after the watcher left counts for nothing.
        bus.send(host("StatusNotifierHostRegistered"));
        let get = bus.expect_call("Get");
        bus.send(Message::signal(BUS_PATH, BUS_NAME, "NameOwnerChanged", vec![Value::str(WATCHER), Value::str(":1.3"), Value::str("")]));
        bus.reply(&get, vec![Value::variant(Value::Bool(true))]);
        assert_eq!(bus.call(ITEM_PATH, PEER, "Ping", vec![]).kind, Kind::Return);
        assert!(!setup.shared.sni_shown());
        setup.item.stop();
    }

    #[test]
    fn the_item_reconnects_and_stops_at_once() {
        let setup = setup();
        let mut bus = open(&setup);
        let register = bus.expect_call("RegisterStatusNotifierItem");
        bus.reply(&register, vec![]);
        bus.answer_host(true);
        wait_until("shown", || setup.shared.sni_shown());
        drop(bus);
        wait_until("lost", || !setup.shared.sni_shown());
        // The next attempt (after a second's pause) takes a new connection.
        let mut bus = open(&setup);
        let register = bus.expect_call("RegisterStatusNotifierItem");
        bus.reply(&register, vec![]);
        bus.answer_host(true);
        wait_until("shown again", || setup.shared.sni_shown());
        // Stop cuts the connection: the bus sees the end of the stream.
        setup.item.stop();
        assert!(bus.reader.read().is_err());
        wait_until("stopped", || !setup.shared.sni_shown());
    }

    #[test]
    fn a_taken_name_falls_back_to_the_unique_name() {
        let setup = setup();
        let (ours, theirs) = UnixStream::pair().unwrap();
        setup.streams.send(theirs).unwrap();
        let mut bus = FakeBus::new(ours);
        bus.accept_auth();
        let hello = bus.expect_call("Hello");
        bus.reply(&hello, vec![Value::str(":1.55")]);
        let request = bus.expect_call("RequestName");
        let add_match = bus.expect_call("AddMatch");
        // 3: EXISTS (someone else owns it).
        bus.reply(&request, vec![Value::U32(3)]);
        bus.reply(&add_match, vec![]);
        bus.expect_call("AddMatch");
        let register = bus.expect_call("RegisterStatusNotifierItem");
        assert_eq!(register.body, [Value::str(":1.55")]);
        // A call that wants no reply gets none: the next message is the Ping's answer.
        let mut quiet = Message::call(":1.55", ITEM_PATH, ITEM_IFACE, "Explode", vec![]);
        quiet.flags = dbus::NO_REPLY_EXPECTED;
        bus.send(quiet);
        assert_eq!(bus.call(ITEM_PATH, PEER, "Ping", vec![]).kind, Kind::Return);
        setup.item.stop();
    }

    /// On the real session bus: `cargo test -p caute-tray real_session_bus -- --ignored --nocapture`.
    /// Waits `CAUTE_TRAY_WAIT` seconds (default 0) for checks with busctl, then
    /// plays a StatusNotifierWatcher itself to see the item register.
    #[test]
    #[ignore = "needs a session bus"]
    fn real_session_bus() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let shared = Arc::new(Shared::new(config(), move |event| {
            eprintln!("event: {event:?}");
            sink.lock().unwrap().push(event);
        }));
        *lock(&shared.state) = TrayState { unread: 0, tooltip: "real bus".into(), window_visible: false, close_to_tray: true, dark: false };
        let item = start(Arc::clone(&shared)).expect("DBUS_SESSION_BUS_ADDRESS");
        eprintln!("item: org.kde.StatusNotifierItem-{}-1", std::process::id());
        let wait: u64 = std::env::var("CAUTE_TRAY_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        thread::sleep(Duration::from_secs(wait));
        eprintln!("events so far: {:?}", events.lock().unwrap());

        // Play the watcher with a connection of our own.
        let address = dbus::session_address().unwrap();
        let stream = dbus::connect(&address).unwrap();
        let sender = Arc::new(Sender::new(&stream).unwrap());
        let mut watcher = dbus::handshake(stream, Arc::clone(&sender)).unwrap();
        let request = Message::call(BUS_NAME, BUS_PATH, BUS_NAME, "RequestName", vec![Value::str(WATCHER), Value::U32(4)]);
        let serial = sender.send(&request).unwrap();
        loop {
            let message = watcher.reader.read().unwrap();
            if message.reply_serial == Some(serial) {
                assert_eq!(message.body, [Value::U32(1)], "the watcher name is free");
                break;
            }
        }
        let register = loop {
            let message = watcher.reader.read().unwrap();
            if message.kind == Kind::Call && message.member() == "RegisterStatusNotifierItem" {
                break message;
            }
        };
        eprintln!("watcher got RegisterStatusNotifierItem({:?}) from {:?}", register.body, register.sender);
        assert_eq!(register.body, [Value::str(format!("org.kde.StatusNotifierItem-{}-1", std::process::id()))]);
        assert!(!shared.sni_shown());
        sender.send(&Message::method_return(&register, vec![])).unwrap();
        let get = loop {
            let message = watcher.reader.read().unwrap();
            if message.kind == Kind::Call && message.member() == "Get" {
                break message;
            }
        };
        assert!(!shared.sni_shown());
        sender.send(&Message::method_return(&get, vec![Value::variant(Value::Bool(true))])).unwrap();
        wait_until("shown", || shared.sni_shown());
        eprintln!("shown after the watcher accepted");
        // A host reads the item through the bus, as the watcher would hand it on.
        let get = Message::call(register.body[0].as_str().unwrap(), ITEM_PATH, PROPERTIES, "Get", vec![Value::str(ITEM_IFACE), Value::str("Status")]);
        let serial = sender.send(&get).unwrap();
        loop {
            let message = watcher.reader.read().unwrap();
            if message.reply_serial == Some(serial) {
                assert_eq!(message.body, [Value::variant(Value::str("Active"))]);
                break;
            }
        }
        // Leaving releases the name: the item learns the watcher is gone.
        sender.shutdown();
        drop(watcher);
        wait_until("hidden", || !shared.sni_shown());
        eprintln!("hidden after the watcher left");
        item.stop();
    }
}
