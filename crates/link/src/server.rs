//! The running link: the WebSocket listener, one thread per phone, UDP
//! discovery, and the thread that delivers events.
//!
//! All sockets are non-blocking and polled every few milliseconds. That keeps
//! every thread responsive to [`LinkHandle::stop`] and behaves the same on
//! Windows and Linux (socket read timeouts do not: Windows reports them as
//! errors tungstenite treats as fatal).

use std::collections::{BTreeMap, HashSet};
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use log::{debug, error, info, warn};
use tungstenite::handshake::HandshakeError;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::{HeaderValue, StatusCode, header};
use tungstenite::protocol::frame::CloseFrame;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{WebSocket, WebSocketConfig};
use tungstenite::{Bytes, Error as WsError, Message};

use crate::archive::{Archive, CallRecord};
use crate::calls::{Changes, Tracker};
use crate::config::{LinkConfig, Pairing};
use crate::event::{Call, CallState, Direction, LinkEvent, LinkStatus, PhoneId, PhoneInfo, Role};
use crate::util::{MAX_SAFE_INTEGER, js_len, js_trim, lock, now_ms};
use crate::wire::{
    MAX_LEGACY_PHONE_LENGTH, MAX_NAME_LENGTH, PhoneFrame, WireCall, customer_name_frame, discovery_reply, is_phone, order_created_frame, parse_phone_frame,
    record_ack_frame,
};

/// A connection must finish the WebSocket handshake within this time.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Pause between polls of an idle phone socket.
const POLL: Duration = Duration::from_millis(20);
/// Pause between polls of the listening socket.
const ACCEPT_POLL: Duration = Duration::from_millis(50);
/// Discovery socket read timeout (how quickly its thread notices a stop).
const DISCOVERY_POLL: Duration = Duration::from_millis(250);
/// A port that could not be bound is tried again this often (as on the old till).
const REBIND_EVERY: Duration = Duration::from_secs(5);
/// More simultaneous connections than any cafe has phones.
const MAX_CONNECTIONS: usize = 32;
/// Largest message accepted from a phone (the old till's `maxPayload`).
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// A phone that stops reading is dropped once this much is waiting for it.
const MAX_WRITE_BUFFER: usize = 1 << 20;
/// Call ids remembered per connection for "cached name already sent".
const MAX_NAMED_CALLS: usize = 200;
/// Consecutive unexplained discovery socket errors before it is reopened.
const MAX_DISCOVERY_FAILURES: u32 = 20;

/// Starts the link: listens for phones on the WebSocket port, answers UDP
/// discovery, and delivers [`LinkEvent`]s in order on a background thread.
///
/// Returns an error only for an invalid configuration, an unusable data
/// folder or a thread that cannot start. A port that is busy (another till
/// app is running, for example) is reported through [`LinkHandle::status`] and
/// a [`LinkEvent::Status`] event, and retried every five seconds.
///
/// `on_event` must return quickly and must not wait for the thread that will
/// call [`LinkHandle::stop`] (forward events to the UI thread instead).
pub fn start(config: LinkConfig, on_event: impl Fn(LinkEvent) + Send + Sync + 'static) -> io::Result<LinkHandle> {
    config.validate()?;
    let archive = Archive::open(&config.data_dir)?;
    let (sender, receiver) = mpsc::channel();
    let delivery = thread::Builder::new().name("alpha-pos-link-events".into()).spawn(move || deliver(receiver, on_event))?;
    let state = State {
        listening: false,
        discovery: false,
        port: config.port,
        discovery_port: config.discovery_port,
        listen_error: None,
        discovery_error: None,
        phones: BTreeMap::new(),
        calls: Tracker::default(),
    };
    let shared = Arc::new(Shared {
        config,
        stop: AtomicBool::new(false),
        events: Mutex::new(Some(sender)),
        state: Mutex::new(state),
        archive: Mutex::new(archive),
        connections: Mutex::new(Vec::new()),
        next_phone: AtomicU64::new(0),
    });
    // Dropping the handle on an early return below stops whatever already runs.
    let mut handle = LinkHandle { shared: Arc::clone(&shared), workers: Vec::new(), delivery: Some(delivery) };
    // Bind once right away so `status()` is accurate when this returns.
    let listener = bind_listener(&shared);
    let discovery = bind_discovery(&shared);
    let worker = Arc::clone(&shared);
    handle.workers.push(thread::Builder::new().name("alpha-pos-link-accept".into()).spawn(move || accept_loop(&worker, listener))?);
    let worker = Arc::clone(&shared);
    handle.workers.push(thread::Builder::new().name("alpha-pos-link-discovery".into()).spawn(move || discovery_loop(&worker, discovery))?);
    Ok(handle)
}

/// Controls a running link. Dropping it stops the link like [`LinkHandle::stop`].
pub struct LinkHandle {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    delivery: Option<JoinHandle<()>>,
}

impl LinkHandle {
    /// Whether the ports are bound, and why not.
    pub fn status(&self) -> LinkStatus {
        lock(&self.shared.state).status()
    }

    /// The connected phones, in connection order.
    pub fn phones(&self) -> Vec<PhoneInfo> {
        lock(&self.shared.state).phones.values().map(|phone| phone.info.clone()).collect()
    }

    /// Calls live on any phone right now: active first, then ringing, then
    /// waiting; newest first within each.
    pub fn calls(&self) -> Vec<Call> {
        lock(&self.shared.state).calls.live_calls()
    }

    /// The pairing QR with the ports actually in use.
    pub fn pairing(&self) -> Pairing {
        let (port, discovery_port) = {
            let state = lock(&self.shared.state);
            (state.port, state.discovery_port)
        };
        self.shared.config.pairing_for(port, discovery_port)
    }

    /// The customer name this till has stored for a number, if any.
    pub fn customer_name(&self, number: &str) -> Option<String> {
        lock(&self.shared.archive).customer_name(number)
    }

    /// Tells every connected phone the customer's name for a number (after a
    /// customer lookup, or when an order is saved with a name) and remembers
    /// it: later calls from that number get the name automatically.
    ///
    /// The phones are told even if saving the name fails; the error is returned.
    pub fn send_customer_name(&self, number: &str, name: &str) -> io::Result<()> {
        let (number, name) = (js_trim(number), js_trim(name));
        if number.is_empty() || js_len(number) > MAX_LEGACY_PHONE_LENGTH || name.is_empty() || js_len(name) > MAX_NAME_LENGTH {
            return Err(io::Error::new(ErrorKind::InvalidInput, "a customer name needs a number of up to 80 characters and a name of up to 240"));
        }
        self.shared.broadcast(&customer_name_frame(number, name));
        lock(&self.shared.archive).set_customer_name(number, name)
    }

    /// Tells every connected phone that an order was saved for this number, so
    /// the phone links it to the caller's latest call in its reports. Returns
    /// false (and sends nothing) for a number without digits or an order id
    /// outside 1..=2^53-1.
    pub fn send_order_created(&self, number: &str, order_id: u64) -> bool {
        let trimmed = js_trim(number);
        if !is_phone(number) || !trimmed.bytes().any(|b| b.is_ascii_digit()) || order_id == 0 || order_id > MAX_SAFE_INTEGER {
            return false;
        }
        self.shared.broadcast(&order_created_frame(trimmed, order_id, now_ms()));
        true
    }

    /// Stops the link: closes every phone connection (phones keep retrying
    /// and reconnect after the next start) and the ports. The last events,
    /// ended calls and disconnected phones, are delivered before this returns.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if self.delivery.is_none() {
            return;
        }
        self.shared.stop.store(true, Ordering::SeqCst);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        // The accept thread is gone, so no connection can be added any more.
        let connections = std::mem::take(&mut *lock(&self.shared.connections));
        for connection in connections {
            let _ = connection.join();
        }
        // Closing the channel lets the event thread deliver what is queued and end.
        lock(&self.shared.events).take();
        if let Some(delivery) = self.delivery.take()
            && delivery.thread().id() != thread::current().id()
        {
            let _ = delivery.join();
        }
    }
}

impl Drop for LinkHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl std::fmt::Debug for LinkHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkHandle").field("status", &self.status()).finish_non_exhaustive()
    }
}

/// State shared by the link's threads.
struct Shared {
    config: LinkConfig,
    stop: AtomicBool,
    /// Taken (closed) when the link stops.
    events: Mutex<Option<Sender<LinkEvent>>>,
    /// Lock order: `state` before `events`; `archive` is never held with `state`.
    state: Mutex<State>,
    archive: Mutex<Archive>,
    connections: Mutex<Vec<JoinHandle<()>>>,
    next_phone: AtomicU64,
}

struct State {
    listening: bool,
    discovery: bool,
    port: u16,
    discovery_port: u16,
    listen_error: Option<String>,
    discovery_error: Option<String>,
    phones: BTreeMap<PhoneId, Connected>,
    calls: Tracker,
}

impl State {
    fn status(&self) -> LinkStatus {
        let error = match (&self.listen_error, &self.discovery_error) {
            (Some(listen), Some(discovery)) => Some(format!("{listen}; {discovery}")),
            (Some(only), None) | (None, Some(only)) => Some(only.clone()),
            (None, None) => None,
        };
        LinkStatus { listening: self.listening, discovery: self.discovery, port: self.port, discovery_port: self.discovery_port, error }
    }
}

struct Connected {
    info: PhoneInfo,
    /// Frames for the phone's connection thread to send.
    outbox: Sender<String>,
}

/// Per-connection protocol state.
struct Session {
    id: PhoneId,
    /// 2 until the phone says hello. Protocol 3 phones also send the protocol
    /// 2 frames for old tills; those are then ignored.
    protocol: u32,
    /// Calls whose stored customer name was already sent on this connection.
    named: HashSet<String>,
}

impl Shared {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn emit(&self, event: LinkEvent) {
        if let Some(events) = lock(&self.events).as_ref() {
            // Fails only once the link is stopping; nothing is listening then.
            let _ = events.send(event);
        }
    }

    fn emit_changes(&self, changes: Changes) {
        for (change, call) in changes {
            self.emit(LinkEvent::Call { change, call });
        }
    }

    /// Changes the listening state and reports it when the status changed.
    fn update_status(&self, update: impl FnOnce(&mut State)) {
        let mut state = lock(&self.state);
        let before = state.status();
        update(&mut state);
        let after = state.status();
        if after != before {
            self.emit(LinkEvent::Status(after));
        }
    }

    fn listening_port(&self) -> Option<u16> {
        let state = lock(&self.state);
        state.listening.then_some(state.port)
    }

    fn broadcast(&self, frame: &str) {
        for phone in lock(&self.state).phones.values() {
            // A closed outbox belongs to a connection that is just ending.
            let _ = phone.outbox.send(frame.to_owned());
        }
    }

    fn register(&self, address: SocketAddr, outbox: Sender<String>) -> PhoneId {
        let id = PhoneId(self.next_phone.fetch_add(1, Ordering::SeqCst) + 1);
        let info = PhoneInfo { id, address, role: Role::Operator, protocol: 2, app: String::new(), connected_at_ms: now_ms() };
        let mut state = lock(&self.state);
        state.calls.connect(id);
        state.phones.insert(id, Connected { info: info.clone(), outbox });
        self.emit(LinkEvent::PhoneConnected(info));
        id
    }

    fn unregister(&self, id: PhoneId) {
        let mut state = lock(&self.state);
        let changes = state.calls.disconnect(id, now_ms());
        self.emit_changes(changes);
        if let Some(gone) = state.phones.remove(&id) {
            self.emit(LinkEvent::PhoneDisconnected(gone.info));
        }
    }

    fn hello(&self, id: PhoneId, protocol: u32, role: Role, app: String) {
        let mut state = lock(&self.state);
        state.calls.set_role(id, role);
        let Some(phone) = state.phones.get_mut(&id) else { return };
        let before = phone.info.clone();
        phone.info.protocol = protocol;
        phone.info.role = role;
        phone.info.app = app;
        if phone.info != before {
            let info = phone.info.clone();
            self.emit(LinkEvent::PhoneUpdated(info));
        }
    }

    fn snapshot(&self, id: PhoneId, calls: Vec<WireCall>) {
        let mut state = lock(&self.state);
        let changes = state.calls.snapshot(id, calls, now_ms());
        self.emit_changes(changes);
    }

    fn legacy_start(&self, id: PhoneId, number: String, direction: Direction, test: bool) {
        let mut state = lock(&self.state);
        let changes = state.calls.legacy_start(id, number, direction, test, now_ms());
        self.emit_changes(changes);
    }

    fn legacy_end(&self, id: PhoneId, number: String, test: bool) {
        let mut state = lock(&self.state);
        let changes = state.calls.legacy_end(id, number, test, now_ms());
        self.emit_changes(changes);
    }

    /// Stores a record; returns the acknowledgement to send, or `None` so the
    /// phone sends the record again later.
    fn store_record(&self, phone: PhoneId, record: &CallRecord) -> Option<String> {
        let saved = lock(&self.archive).save(record);
        match saved {
            Ok(saved) => {
                if let Some(stored) = saved.changed {
                    self.emit(LinkEvent::CallRecord { phone, record: stored });
                }
                Some(record_ack_frame(&record.id, saved.ack_revision))
            }
            Err(error) => {
                warn!("cannot store call record {}: {error}; the phone will send it again", record.id);
                None
            }
        }
    }

    fn cached_name(&self, number: &str) -> Option<String> {
        lock(&self.archive).customer_name(number)
    }

    /// Stored names for live calls the phone has no name for, once per call
    /// and connection (as the old till did, without waiting for a lookup).
    fn names_to_send(&self, session: &mut Session, calls: &[WireCall]) -> Vec<(String, String)> {
        let archive = lock(&self.archive);
        let mut names = Vec::new();
        for call in calls {
            if call.state == CallState::Ended || call.number.is_empty() || call.customer_name.is_some() || session.named.contains(&call.id) {
                continue;
            }
            let Some(name) = archive.customer_name(&call.number) else { continue };
            if session.named.len() >= MAX_NAMED_CALLS {
                session.named.clear();
            }
            session.named.insert(call.id.clone());
            names.push((call.number.clone(), name));
        }
        names
    }
}

/// Calls the app's handler for each event, in order. A panicking handler
/// does not stop later events.
fn deliver(receiver: Receiver<LinkEvent>, on_event: impl Fn(LinkEvent)) {
    for event in receiver {
        if panic::catch_unwind(AssertUnwindSafe(|| on_event(event))).is_err() {
            error!("the operator link event handler panicked; later events are still delivered");
        }
    }
}

fn bind_listener(shared: &Shared) -> Option<TcpListener> {
    let address = SocketAddr::new(shared.config.bind_ip, shared.config.port);
    let bound = TcpListener::bind(address).and_then(|listener| {
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok((listener, port))
    });
    match bound {
        Ok((listener, port)) => {
            info!("operator link listening on {}:{port}", shared.config.bind_ip);
            shared.update_status(|state| {
                state.listening = true;
                state.port = port;
                state.listen_error = None;
            });
            Some(listener)
        }
        Err(error) => {
            warn!("operator link cannot listen on {address}: {error}");
            shared.update_status(|state| {
                state.listening = false;
                state.listen_error = Some(format!("WebSocket port {} is unavailable: {error}", address.port()));
            });
            None
        }
    }
}

fn bind_discovery(shared: &Shared) -> Option<UdpSocket> {
    let address = SocketAddr::new(shared.config.bind_ip, shared.config.discovery_port);
    let bound = UdpSocket::bind(address).and_then(|socket| {
        socket.set_read_timeout(Some(DISCOVERY_POLL))?;
        let port = socket.local_addr()?.port();
        Ok((socket, port))
    });
    match bound {
        Ok((socket, port)) => {
            shared.update_status(|state| {
                state.discovery = true;
                state.discovery_port = port;
                state.discovery_error = None;
            });
            Some(socket)
        }
        Err(error) => {
            warn!("operator link cannot answer discovery on {address}: {error}");
            shared.update_status(|state| {
                state.discovery = false;
                state.discovery_error = Some(format!("discovery port {} is unavailable: {error}", address.port()));
            });
            None
        }
    }
}

fn accept_loop(shared: &Arc<Shared>, mut listener: Option<TcpListener>) {
    let mut retry_at = Instant::now() + REBIND_EVERY;
    while !shared.stopping() {
        let accepted = match &listener {
            Some(active) => active.accept(),
            None => {
                if Instant::now() >= retry_at {
                    listener = bind_listener(shared);
                    retry_at = Instant::now() + REBIND_EVERY;
                } else {
                    thread::sleep(ACCEPT_POLL);
                }
                continue;
            }
        };
        match accepted {
            Ok((stream, address)) => spawn_connection(shared, stream, address),
            Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(ACCEPT_POLL),
            Err(error) => {
                // Transient (a client gave up mid-accept, out of handles).
                debug!("accept failed: {error}");
                thread::sleep(ACCEPT_POLL);
            }
        }
    }
    drop(listener);
    shared.update_status(|state| state.listening = false);
}

/// Answers the phones' UDP discovery broadcasts with this till's port.
fn discovery_loop(shared: &Shared, mut socket: Option<UdpSocket>) {
    let mut buffer = [0u8; 4096];
    let mut failures = 0u32;
    let mut retry_at = Instant::now() + REBIND_EVERY;
    while !shared.stopping() {
        let Some(active) = &socket else {
            if Instant::now() >= retry_at {
                socket = bind_discovery(shared);
                retry_at = Instant::now() + REBIND_EVERY;
            } else {
                thread::sleep(ACCEPT_POLL);
            }
            continue;
        };
        match active.recv_from(&mut buffer) {
            Ok((size, sender)) => {
                failures = 0;
                // Only send phones here while the WebSocket port is really ours.
                let Some(port) = shared.listening_port() else { continue };
                let Some(reply) = discovery_reply(&buffer[..size], &shared.config.device_id, port) else { continue };
                match active.send_to(&reply, sender) {
                    Ok(_) => debug!("answered discovery from {sender}"),
                    Err(error) => debug!("cannot answer discovery from {sender}: {error}"),
                }
            }
            // Timeouts let the loop notice a stop. Windows reports an ICMP
            // "port unreachable" for an earlier reply as a reset on the next read.
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => {
                failures += 1;
                if failures < MAX_DISCOVERY_FAILURES {
                    thread::sleep(DISCOVERY_POLL);
                    continue;
                }
                warn!("reopening the discovery socket after repeated errors: {error}");
                socket = None;
                failures = 0;
                retry_at = Instant::now() + REBIND_EVERY;
                shared.update_status(|state| {
                    state.discovery = false;
                    state.discovery_error = Some(format!("discovery port failed: {error}"));
                });
            }
        }
    }
    drop(socket);
    shared.update_status(|state| state.discovery = false);
}

fn spawn_connection(shared: &Arc<Shared>, stream: TcpStream, address: SocketAddr) {
    let mut connections = lock(&shared.connections);
    connections.retain(|connection| !connection.is_finished());
    if connections.len() >= MAX_CONNECTIONS {
        warn!("refusing {address}: {MAX_CONNECTIONS} connections are open already");
        return;
    }
    let worker = Arc::clone(shared);
    match thread::Builder::new().name("alpha-pos-link-phone".into()).spawn(move || serve(&worker, stream, address)) {
        Ok(connection) => connections.push(connection),
        Err(error) => warn!("cannot start a thread for {address}: {error}"),
    }
}

/// One phone connection, from handshake to goodbye.
fn serve(shared: &Shared, stream: TcpStream, address: SocketAddr) {
    if let Err(error) = stream.set_nonblocking(true) {
        debug!("cannot use the connection from {address}: {error}");
        return;
    }
    let _ = stream.set_nodelay(true);
    let Some(mut socket) = handshake(shared, stream, address) else { return };
    let (outbox, inbox) = mpsc::channel();
    let id = shared.register(address, outbox);
    info!("phone {id} connected from {address}");
    let mut session = Session { id, protocol: 2, named: HashSet::new() };
    let reason = converse(shared, &mut socket, &inbox, &mut session);
    info!("phone {id} disconnected: {reason}");
    shared.unregister(id);
}

/// The WebSocket handshake. Only a request carrying the pairing token
/// (`ws://…:8765?token=…`, any path) is accepted; anything else gets HTTP
/// 401, which the phone shows as "pairing key rejected, rescan the QR".
fn handshake(shared: &Shared, stream: TcpStream, address: SocketAddr) -> Option<WebSocket<TcpStream>> {
    let token = shared.config.token.clone();
    // The error type is tungstenite's; it cannot be boxed.
    #[allow(clippy::result_large_err)]
    let check = move |request: &Request, response: Response| {
        if token_matches(request.uri().query(), &token) { Ok(response) } else { Err(unauthorized()) }
    };
    let config =
        WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE_BYTES)).max_frame_size(Some(MAX_MESSAGE_BYTES)).max_write_buffer_size(MAX_WRITE_BUFFER);
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let mut attempt = tungstenite::accept_hdr_with_config(stream, check, Some(config));
    loop {
        match attempt {
            Ok(socket) => return Some(socket),
            Err(HandshakeError::Interrupted(pending)) => {
                if shared.stopping() || Instant::now() >= deadline {
                    debug!("handshake with {address} timed out");
                    return None;
                }
                thread::sleep(POLL);
                attempt = pending.handshake();
            }
            Err(HandshakeError::Failure(WsError::Http(response))) => {
                info!("refused {address}: HTTP {} (wrong or missing pairing token)", response.status());
                return None;
            }
            Err(HandshakeError::Failure(error)) => {
                debug!("handshake with {address} failed: {error}");
                return None;
            }
        }
    }
}

/// The 401 the old till's WebSocket library sent for a wrong token.
fn unauthorized() -> ErrorResponse {
    let mut response = ErrorResponse::new(Some("Unauthorized".to_owned()));
    *response.status_mut() = StatusCode::UNAUTHORIZED;
    let headers = response.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("12"));
    response
}

/// Whether the query's first `token` parameter equals the pairing token
/// (`URLSearchParams.get('token')` on the old till), compared in constant time.
fn token_matches(query: Option<&str>, token: &str) -> bool {
    let Some(query) = query else { return false };
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if form_decode(key) == "token" {
            let given = form_decode(value);
            let (given, expected) = (given.as_bytes(), token.as_bytes());
            return given.len() == expected.len() && given.iter().zip(expected).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0;
        }
    }
    false
}

/// Decodes `application/x-www-form-urlencoded` text: `+` is a space and `%XX`
/// a byte; malformed escapes stay as written.
fn form_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let hex_value = |byte: u8| char::from(byte).to_digit(16);
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if index + 2 < bytes.len() => match (hex_value(bytes[index + 1]), hex_value(bytes[index + 2])) {
                (Some(high), Some(low)) => {
                    out.push((high * 16 + low) as u8);
                    index += 2;
                }
                _ => out.push(b'%'),
            },
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Talks to the phone until it goes away or the link stops; returns why it ended.
fn converse(shared: &Shared, socket: &mut WebSocket<TcpStream>, inbox: &Receiver<String>, session: &mut Session) -> String {
    let idle_timeout = shared.config.idle_timeout;
    let ping_every = idle_timeout / 3;
    let mut last_heard = Instant::now();
    let mut last_ping = Instant::now();
    let mut unflushed = false;
    loop {
        if shared.stopping() {
            let _ = socket.close(Some(CloseFrame { code: CloseCode::Away, reason: "Till stopped".into() }));
            return "the link stopped".into();
        }
        let mut busy = false;
        // Frames the app asked to send (customer names, saved orders).
        while let Ok(frame) = inbox.try_recv() {
            if let Err(reason) = queue(socket, Message::text(frame)) {
                return reason;
            }
            busy = true;
            unflushed = true;
        }
        // Our own pings detect a phone that vanished without closing (Wi-Fi lost).
        if last_ping.elapsed() >= ping_every {
            if let Err(reason) = queue(socket, Message::Ping(Bytes::new())) {
                return reason;
            }
            last_ping = Instant::now();
            unflushed = true;
        }
        match socket.read() {
            Ok(message) => {
                last_heard = Instant::now();
                busy = true;
                match handle_message(shared, socket, session, message) {
                    Ok(wrote) => unflushed |= wrote,
                    Err(reason) => return reason,
                }
            }
            Err(WsError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
            Err(WsError::ConnectionClosed | WsError::AlreadyClosed) => return "closed by the phone".into(),
            Err(error) => return error.to_string(),
        }
        if unflushed {
            match socket.flush() {
                Ok(()) => unflushed = false,
                Err(WsError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => return error.to_string(),
            }
        }
        if last_heard.elapsed() > idle_timeout {
            return format!("silent for {} ms", idle_timeout.as_millis());
        }
        if !busy {
            thread::sleep(POLL);
        }
    }
}

/// Buffers a frame for sending; `Err` when the connection is unusable.
fn queue(socket: &mut WebSocket<TcpStream>, message: Message) -> Result<(), String> {
    match socket.write(message) {
        Ok(()) => Ok(()),
        // The frame stays in tungstenite's buffer and goes out with a later flush.
        Err(WsError::Io(error)) if error.kind() == ErrorKind::WouldBlock => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// Handles one message from the phone; returns whether a reply was queued.
fn handle_message(shared: &Shared, socket: &mut WebSocket<TcpStream>, session: &mut Session, message: Message) -> Result<bool, String> {
    match message {
        Message::Text(text) => handle_frame(shared, socket, session, text.as_str()),
        // The old till read binary frames as UTF-8 text too.
        Message::Binary(bytes) => handle_frame(shared, socket, session, &String::from_utf8_lossy(&bytes)),
        // Pings are answered by tungstenite; pongs and close frames need nothing here.
        _ => Ok(false),
    }
}

fn handle_frame(shared: &Shared, socket: &mut WebSocket<TcpStream>, session: &mut Session, text: &str) -> Result<bool, String> {
    let Some(frame) = parse_phone_frame(text) else {
        debug!("phone {}: ignored a malformed or unknown frame", session.id);
        return Ok(false);
    };
    let mut wrote = false;
    // Durable records first, as on the old till: store, then acknowledge.
    let record = match &frame {
        PhoneFrame::CallRecord(record) | PhoneFrame::LegacyEnd { record: Some(record), .. } => Some(record),
        _ => None,
    };
    if let Some(ack) = record.and_then(|record| shared.store_record(session.id, record)) {
        queue(socket, Message::text(ack))?;
        wrote = true;
    }
    match frame {
        PhoneFrame::CallRecord(_) => {}
        PhoneFrame::Hello { protocol, role, app } => {
            session.protocol = protocol;
            shared.hello(session.id, protocol, role, app);
        }
        PhoneFrame::CallState(calls) => {
            for (number, name) in shared.names_to_send(session, &calls) {
                queue(socket, Message::text(customer_name_frame(&number, &name)))?;
                wrote = true;
            }
            shared.snapshot(session.id, calls);
        }
        // Protocol 3 phones repeat their snapshots in these frames for old tills.
        PhoneFrame::LegacyStart { .. } | PhoneFrame::LegacyEnd { .. } if session.protocol >= 3 => {}
        PhoneFrame::LegacyStart { number, direction, test } => {
            if let Some(name) = shared.cached_name(&number) {
                queue(socket, Message::text(customer_name_frame(&number, &name)))?;
                wrote = true;
            }
            shared.legacy_start(session.id, number, direction, test);
        }
        PhoneFrame::LegacyEnd { number, test, .. } => shared.legacy_end(session.id, number, test),
    }
    Ok(wrote)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_check_reads_the_query_like_urlsearchparams() {
        assert!(token_matches(Some("token=abc"), "abc"));
        assert!(token_matches(Some("x=1&token=abc&token=zzz"), "abc"));
        assert!(token_matches(Some("t%6Fken=a%62c"), "abc"));
        assert!(!token_matches(Some("token=abcd"), "abc"));
        assert!(!token_matches(Some("token="), "abc"));
        assert!(!token_matches(Some("tokens=abc"), "abc"));
        assert!(!token_matches(None, "abc"));
        assert_eq!(form_decode("a+b%2Bc%zz%4"), "a b+c%zz%4");
    }
}
