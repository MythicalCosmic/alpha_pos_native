//! End-to-end tests: a fake phone, speaking the Android app's protocol, talks
//! to a real link over loopback. Every socket is bound to 127.0.0.1 with an
//! ephemeral port, so nothing here can reach a real phone or till.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use alpha_pos_link::{Call, CallChange, CallState, Direction, LinkConfig, LinkEvent, LinkHandle, LinkSettings, PhoneInfo, Role, start};
use serde_json::{Value, json};
use tungstenite::handshake::HandshakeError;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::{Message, WebSocket};

const WAIT: Duration = Duration::from_secs(5);

fn data_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("alpha-pos-link-test-{name}-{}-{nanos}", std::process::id()))
}

/// A link on loopback with ephemeral ports, and the events it delivered.
struct Till {
    link: Option<LinkHandle>,
    events: Receiver<LinkEvent>,
    dir: PathBuf,
    settings: LinkSettings,
}

impl Till {
    fn start(name: &str) -> Till {
        Till::start_in(data_dir(name), |_| {})
    }

    fn start_in(dir: PathBuf, adjust: impl FnOnce(&mut LinkConfig)) -> Till {
        let settings = LinkSettings::load_or_create(&dir).expect("pairing settings");
        let mut config = LinkConfig::new(&settings, "Test till", &dir);
        config.bind_ip = Ipv4Addr::LOCALHOST.into();
        config.port = 0;
        config.discovery_port = 0;
        adjust(&mut config);
        let (sender, events) = mpsc::channel();
        let link = start(config, move |event| {
            let _ = sender.send(event);
        })
        .expect("link starts");
        Till { link: Some(link), events, dir, settings }
    }

    fn link(&self) -> &LinkHandle {
        self.link.as_ref().expect("link running")
    }

    fn url(&self) -> String {
        self.link().pairing().url
    }

    fn stop(&mut self) {
        if let Some(link) = self.link.take() {
            link.stop();
        }
    }

    /// The next event `accept` takes, skipping others; panics after `wait`.
    fn wait_for(&self, what: &str, wait: Duration, accept: impl Fn(&LinkEvent) -> bool) -> LinkEvent {
        let deadline = Instant::now() + wait;
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) if accept(&event) => return event,
                Ok(_) => {}
                Err(_) => panic!("no {what} event"),
            }
        }
    }

    fn call(&self) -> (CallChange, Call) {
        match self.wait_for("call", WAIT, |event| matches!(event, LinkEvent::Call { .. })) {
            LinkEvent::Call { change, call } => (change, call),
            _ => unreachable!(),
        }
    }

    fn connected(&self) -> PhoneInfo {
        match self.wait_for("connect", WAIT, |event| matches!(event, LinkEvent::PhoneConnected(_))) {
            LinkEvent::PhoneConnected(info) => info,
            _ => unreachable!(),
        }
    }

    fn updated(&self) -> PhoneInfo {
        match self.wait_for("hello", WAIT, |event| matches!(event, LinkEvent::PhoneUpdated(_))) {
            LinkEvent::PhoneUpdated(info) => info,
            _ => unreachable!(),
        }
    }

    fn disconnected(&self) -> PhoneInfo {
        match self.wait_for("disconnect", WAIT, |event| matches!(event, LinkEvent::PhoneDisconnected(_))) {
            LinkEvent::PhoneDisconnected(info) => info,
            _ => unreachable!(),
        }
    }

    /// Fails if a phone, call or record event arrives within `window`.
    fn quiet(&self, window: Duration) {
        let deadline = Instant::now() + window;
        while let Ok(event) = self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            assert!(matches!(event, LinkEvent::Status(_)), "unexpected event {event:?}");
        }
    }
}

impl Drop for Till {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A fake Smart POS Operator phone.
struct Phone {
    socket: WebSocket<TcpStream>,
}

impl Phone {
    /// Connects like the Android app (OkHttp requests `GET /?token=…` for the
    /// QR's `ws://host:port?token=…`).
    fn connect(url: &str) -> Result<Phone, tungstenite::Error> {
        let url = if url.contains("/?") { url.to_owned() } else { url.replacen('?', "/?", 1) };
        let host = url.trim_start_matches("ws://").split(['/', '?']).next().unwrap_or_default().to_owned();
        let stream = TcpStream::connect(host)?;
        stream.set_read_timeout(Some(WAIT))?;
        let (socket, _) = tungstenite::client(url.as_str(), stream).map_err(|error| match error {
            HandshakeError::Failure(error) => error,
            HandshakeError::Interrupted(_) => tungstenite::Error::Io(ErrorKind::WouldBlock.into()),
        })?;
        socket.get_ref().set_read_timeout(Some(Duration::from_millis(50)))?;
        Ok(Phone { socket })
    }

    fn send(&mut self, frame: Value) {
        self.socket.send(Message::text(frame.to_string())).expect("send to the till");
    }

    fn hello(&mut self, role: &str) {
        self.send(json!({ "type": "operator_hello", "protocol": 3, "role": role, "app": "Smart POS Operator 2.2.1" }));
    }

    fn calls(&mut self, calls: Value) {
        self.send(json!({ "type": "call_state", "calls": calls }));
    }

    /// The next text frame from the till (pings are answered on the way).
    fn receive(&mut self) -> Value {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            match self.socket.read() {
                Ok(Message::Text(text)) => return serde_json::from_str(text.as_str()).expect("JSON from the till"),
                Ok(_) => {}
                Err(tungstenite::Error::Io(error)) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) => panic!("connection lost: {error}"),
            }
        }
        panic!("nothing from the till");
    }

    /// Reads (and so answers pings) for `duration`; returns the text frames.
    fn drain(&mut self, duration: Duration) -> Vec<Value> {
        let deadline = Instant::now() + duration;
        let mut frames = Vec::new();
        while Instant::now() < deadline {
            match self.socket.read() {
                Ok(Message::Text(text)) => frames.push(serde_json::from_str(text.as_str()).expect("JSON from the till")),
                Ok(_) => {}
                Err(tungstenite::Error::Io(error)) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) => panic!("connection lost: {error}"),
            }
        }
        frames
    }
}

fn live_call(id: &str, phone: &str, direction: &str, state: &str, since: u64) -> Value {
    json!({ "id": id, "phone": phone, "direction": direction, "state": state, "since": since })
}

#[test]
fn the_handle_and_events_can_cross_threads() {
    fn shareable<T: Send + Sync>() {}
    shareable::<LinkHandle>();
    shareable::<LinkEvent>();
}

#[test]
fn pairing_qr_carries_what_the_phone_checks() {
    let till = Till::start("qr");
    let status = till.link().status();
    assert!(status.listening && status.discovery, "{status:?}");
    let qr: Value = serde_json::from_str(&till.link().pairing().qr_text()).expect("QR is JSON");
    assert_eq!(
        qr,
        json!({
            "version": 2,
            "id": till.settings.id,
            "name": "Test till",
            "url": format!("ws://127.0.0.1:{}?token={}", status.port, till.settings.token),
            "discoveryPort": status.discovery_port,
        })
    );
}

#[test]
fn discovery_finds_the_till_and_the_phone_connects_there() {
    let till = Till::start("discovery");
    let status = till.link().status();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("udp");
    udp.set_read_timeout(Some(Duration::from_millis(500))).expect("timeout");
    let till_address = (Ipv4Addr::LOCALHOST, status.discovery_port);
    let id = till.settings.id.clone();
    // Requests for another till, empty nonces and junk get no answer.
    let ignored = [
        json!({ "type": "operator_discover", "id": "another-till", "nonce": "n0" }).to_string(),
        json!({ "type": "operator_discover", "id": id, "nonce": "" }).to_string(),
        "garbage".to_owned(),
    ];
    for request in &ignored {
        udp.send_to(request.as_bytes(), till_address).expect("send");
    }
    udp.send_to(json!({ "type": "operator_discover", "id": id, "nonce": "n1" }).to_string().as_bytes(), till_address).expect("send");
    let mut buffer = [0u8; 2048];
    let (size, from) = udp.recv_from(&mut buffer).expect("discovery answer");
    let text = String::from_utf8_lossy(&buffer[..size]).into_owned();
    let reply: Value = serde_json::from_str(&text).expect("JSON answer");
    assert_eq!(reply, json!({ "type": "operator_discovered", "id": id, "nonce": "n1", "port": status.port }));
    assert!(!text.contains(&till.settings.token), "the answer must not reveal the pairing secret");
    assert!(udp.recv_from(&mut buffer).is_err(), "only the matching request is answered");

    // Like the phone: reconnect to the answering address on the announced port.
    let url = format!("ws://{}:{}?token={}", from.ip(), reply["port"], till.settings.token);
    let _phone = Phone::connect(&url).expect("connect after discovery");
    till.connected();
}

#[test]
fn wrong_or_missing_token_gets_http_401() {
    let till = Till::start("token");
    let url = till.url();
    let port = till.link().status().port;
    for bad in [url.replace(&till.settings.token, "incorrect"), format!("ws://127.0.0.1:{port}/?other=1")] {
        match Phone::connect(&bad) {
            Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 401),
            Err(error) => panic!("expected HTTP 401, got {error}"),
            Ok(_) => panic!("accepted {bad}"),
        }
    }
    till.quiet(Duration::from_millis(300));
    assert!(till.link().phones().is_empty());
    let _phone = Phone::connect(&url).expect("the right token still works");
    till.connected();
}

#[test]
fn protocol_3_phone_reports_calls_records_and_gets_names_and_orders() {
    let till = Till::start("calls");
    // Learned earlier, e.g. from a customer lookup; no phone is connected yet.
    till.link().send_customer_name("+998 90 123 45 67", "Aziza").expect("store name");

    let mut phone = Phone::connect(&till.url()).expect("connect");
    let connected = till.connected();
    assert_eq!((connected.role, connected.protocol, connected.app.as_str()), (Role::Operator, 2, ""));
    phone.hello("cashier");
    let updated = till.updated();
    assert_eq!((updated.id, updated.role, updated.protocol), (connected.id, Role::Cashier, 3));
    assert_eq!(updated.app, "Smart POS Operator 2.2.1");

    phone.calls(json!([live_call("c1", "+998901234567", "in", "ringing", 1_758_000_000_000)]));
    // The stored name goes straight back to the phone, without a lookup.
    assert_eq!(phone.receive(), json!({ "type": "customer_name", "phone": "+998901234567", "name": "Aziza" }));
    let (change, call) = till.call();
    assert_eq!(change, CallChange::Started);
    assert_eq!(
        (call.id.as_str(), call.number.as_str(), call.direction, call.state, call.role, call.phone),
        ("c1", "+998901234567", Direction::Incoming, CallState::Ringing, Role::Cashier, connected.id)
    );
    assert_eq!((call.since_ms, call.legacy, call.test, call.ended_at_ms), (1_758_000_000_000, false, false, None));

    // The phone now names the call; answering it is an update.
    let mut answered = live_call("c1", "+998901234567", "in", "active", 1_758_000_000_000);
    answered["customerName"] = json!("Aziza");
    phone.calls(json!([answered]));
    let (change, call) = till.call();
    assert_eq!((change, call.state, call.customer_name.as_deref()), (CallChange::Updated, CallState::Active, Some("Aziza")));

    // Protocol 3 phones repeat calls in the old frames; the till ignores those.
    phone.send(json!({ "type": "call_start", "phone": "+998901234567", "direction": "in" }));
    // A second caller waits behind the first.
    let waiting = live_call("c2", "+998931112233", "in", "waiting", 1_758_000_030_000);
    phone.calls(json!([answered, waiting]));
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str(), call.state), (CallChange::Started, "c2", CallState::Waiting));
    let live: Vec<(String, CallState)> = till.link().calls().into_iter().map(|call| (call.id, call.state)).collect();
    assert_eq!(live, [("c1".to_owned(), CallState::Active), ("c2".to_owned(), CallState::Waiting)]);

    // A finished call's record is stored and acknowledged.
    let record = json!({
        "id": "device-17", "phone": "+998901234567", "direction": "in", "startedAt": 1_758_000_000_000_u64,
        "endedAt": 1_758_000_060_000_u64, "outcome": "answered", "talkSeconds": 55, "revision": 1,
    });
    phone.send(json!({ "type": "call_record", "record": record }));
    assert_eq!(phone.receive(), json!({ "type": "call_record_ack", "id": "device-17", "revision": 1 }));
    match till.wait_for("record", WAIT, |event| matches!(event, LinkEvent::CallRecord { .. })) {
        LinkEvent::CallRecord { phone: from, record } => {
            assert_eq!(from, connected.id);
            assert_eq!((record.outcome(), record.talk_seconds(), record.revision), (Some("answered"), Some(55), Some(1)));
            assert_eq!(record.customer_name.as_deref(), Some("Aziza"), "the till's name is stored with the record");
        }
        _ => unreachable!(),
    }
    // Resent unchanged (an ack got lost): acknowledged again, no second event.
    phone.send(json!({ "type": "call_record", "record": record }));
    assert_eq!(phone.receive(), json!({ "type": "call_record_ack", "id": "device-17", "revision": 1 }));
    let files: Vec<PathBuf> = fs::read_dir(till.dir.join("operator-calls").join("records"))
        .expect("records folder")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    assert_eq!(files.len(), 1);
    let stored: Value = serde_json::from_slice(&fs::read(&files[0]).expect("record file")).expect("record JSON");
    assert_eq!((stored["talkSeconds"].clone(), stored["customerName"].clone()), (json!(55), json!("Aziza")));

    // An order saved for the caller reaches the phone.
    assert!(till.link().send_order_created("998901234567", 42));
    let order = phone.receive();
    assert_eq!((order["type"].clone(), order["phone"].clone(), order["orderId"].clone()), (json!("order_created"), json!("998901234567"), json!(42)));
    assert!(order["at"].as_u64().is_some_and(|at| at > 0));

    // Hang up the first call and answer the second.
    let mut hung_up = answered.clone();
    hung_up["state"] = json!("ended");
    let mut taken = waiting.clone();
    taken["state"] = json!("active");
    phone.calls(json!([taken, hung_up]));
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str(), call.state), (CallChange::Updated, "c2", CallState::Active));
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str()), (CallChange::Ended, "c1"));
    assert!(call.ended_at_ms.is_some());
    // The phone keeps listing the ended call for ten minutes: nothing new.
    phone.calls(json!([taken, hung_up]));
    till.quiet(Duration::from_millis(300));

    // The phone goes away: its live call ends with it.
    drop(phone);
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str()), (CallChange::Ended, "c2"));
    assert_eq!(till.disconnected().id, connected.id);
    assert!(till.link().phones().is_empty() && till.link().calls().is_empty());
}

#[test]
fn protocol_2_phone_without_hello_still_works() {
    let till = Till::start("legacy");
    till.link().send_customer_name("998931112233", "Bobur").expect("store name");
    let mut phone = Phone::connect(&till.url()).expect("connect");
    till.connected();
    phone.send(json!({ "type": "call_start", "phone": "+998931112233", "direction": "out" }));
    assert_eq!(phone.receive(), json!({ "type": "customer_name", "phone": "+998931112233", "name": "Bobur" }));
    let (change, started) = till.call();
    assert_eq!(change, CallChange::Started);
    assert!(started.legacy);
    assert_eq!((started.state, started.direction, started.role), (CallState::Active, Direction::Outgoing, Role::Operator));

    // Very old phones attach the record to call_end; it is stored and acknowledged.
    let record = json!({ "id": "r-1", "phone": "+998931112233", "direction": "out", "startedAt": 1000, "endedAt": 2000 });
    phone.send(json!({ "type": "call_end", "phone": "+998931112233", "record": record }));
    assert_eq!(phone.receive(), json!({ "type": "call_record_ack", "id": "r-1" }));
    match till.wait_for("record", WAIT, |event| matches!(event, LinkEvent::CallRecord { .. })) {
        LinkEvent::CallRecord { record, .. } => assert_eq!(record.customer_name.as_deref(), Some("Bobur")),
        _ => unreachable!(),
    }
    let (change, ended) = till.call();
    assert_eq!((change, ended.id), (CallChange::Ended, started.id));
}

#[test]
fn malformed_and_old_version_frames_are_ignored() {
    let till = Till::start("malformed");
    let mut phone = Phone::connect(&till.url()).expect("connect");
    let id = till.connected().id;
    let too_many: Vec<Value> = (0..11).map(|i| live_call(&format!("c{i}"), "+998901234567", "in", "ringing", 1000)).collect();
    phone.socket.send(Message::text("broken JSON")).expect("send");
    for frame in [
        json!([1, 2]),
        json!({ "type": "operator_hello", "protocol": 2, "role": "cashier" }),
        json!({ "type": "operator_hello", "protocol": "3", "role": "cashier" }),
        json!({ "type": "operator_hello", "protocol": 3, "role": "manager" }),
        json!({ "type": "call_state", "calls": [live_call("ok", "+998901234567", "in", "ringing", 1000), live_call("bad", "<script>", "in", "ringing", 1000)] }),
        json!({ "type": "call_state", "calls": too_many }),
        json!({ "type": "call_state", "calls": [live_call("held", "+998901234567", "in", "held", 1000)] }),
        json!({ "type": "call_record", "record": { "id": "r1", "phone": "1", "direction": "in", "startedAt": 0, "endedAt": null } }),
        json!({ "type": "arbitrary-IPC", "phone": "+998901234567" }),
        json!({ "type": "call_start", "phone": {}, "direction": "in" }),
    ] {
        phone.send(frame);
    }
    // Still connected, still a protocol 2 operator phone; binary frames are read as text.
    let start = json!({ "type": "call_start", "phone": "+998901234567", "direction": "in" }).to_string();
    phone.socket.send(Message::binary(start.into_bytes())).expect("send");
    let (change, call) = till.call();
    assert_eq!((change, call.legacy, call.role), (CallChange::Started, true, Role::Operator));
    assert_eq!(till.link().phones()[0].protocol, 2);
    assert!(phone.drain(Duration::from_millis(200)).is_empty(), "nothing is acknowledged for invalid frames");

    // Anything over 64 KiB closes the connection, as on the old till (the
    // till may hang up before the phone finished writing, hence no check).
    let huge = json!({ "type": "call_state", "calls": [], "padding": "x".repeat(70_000) });
    let _ = phone.socket.send(Message::text(huge.to_string()));
    let (change, _) = till.call();
    assert_eq!(change, CallChange::Ended);
    assert_eq!(till.disconnected().id, id);
}

#[test]
fn a_reconnecting_phone_gets_a_new_id_and_its_call_resumes() {
    let till = Till::start("reconnect");
    let url = till.url();
    let calls = json!([live_call("c1", "+998901234567", "out", "active", 2_000), live_call("before", "+998905550000", "in", "ended", 1_000),]);
    let mut phone = Phone::connect(&url).expect("connect");
    let first = till.connected();
    phone.hello("operator");
    till.updated();
    phone.calls(calls.clone());
    assert_eq!(till.call().0, CallChange::Started);
    // A call that ended before the till saw it still counts as a recent caller.
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str()), (CallChange::Ended, "before"));
    let first_seen = till.link().calls()[0].first_seen_ms;

    // Wi-Fi drops: the socket closes without a goodbye.
    drop(phone);
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str()), (CallChange::Ended, "c1"));
    assert_eq!(till.disconnected().id, first.id);

    // The phone reconnects after its back-off and replays its list.
    let mut phone = Phone::connect(&url).expect("reconnect");
    let second = till.connected();
    assert_ne!(second.id, first.id);
    phone.hello("operator");
    till.updated();
    phone.calls(calls);
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str(), call.phone), (CallChange::Started, "c1", second.id));
    assert_eq!(call.first_seen_ms, first_seen, "the till remembers when it first saw the call");
    // The finished call is not announced a second time.
    till.quiet(Duration::from_millis(300));
}

#[test]
fn two_phones_keep_their_own_roles_and_calls() {
    let till = Till::start("two");
    let url = till.url();
    let mut operator = Phone::connect(&url).expect("connect");
    let operator_id = till.connected().id;
    let mut cashier = Phone::connect(&url).expect("connect");
    let cashier_id = till.connected().id;
    operator.hello("operator");
    cashier.hello("cashier");
    till.updated();
    till.updated();
    operator.calls(json!([live_call("o1", "+998901234567", "in", "ringing", 2_000)]));
    till.call();
    // The phone app's test button: a ringing call, "ended" 1.5 s later, then its normal list.
    let mut test = live_call("test-1758000000000", "+998900000000", "in", "ringing", 1_000);
    test["customerName"] = json!("Sinov qo‘ng‘irog‘i");
    cashier.calls(json!([test]));
    let (_, call) = till.call();
    assert!(call.test && call.role == Role::Cashier);
    test["state"] = json!("ended");
    cashier.calls(json!([test]));
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str()), (CallChange::Ended, "test-1758000000000"));
    cashier.calls(json!([live_call("k1", "+998931112233", "in", "active", 1_500)]));
    let (change, call) = till.call();
    assert_eq!((change, call.id.as_str()), (CallChange::Started, "k1"));
    let live: Vec<(String, Role)> = till.link().calls().into_iter().map(|call| (call.id, call.role)).collect();
    assert_eq!(live, [("k1".to_owned(), Role::Cashier), ("o1".to_owned(), Role::Operator)], "active first");
    drop(operator);
    till.disconnected();
    assert_eq!(till.link().phones().iter().map(|phone| phone.id).collect::<Vec<_>>(), [cashier_id]);
    assert_ne!(operator_id, cashier_id);
    assert_eq!(till.link().calls().len(), 1);
}

#[test]
fn a_silent_phone_is_dropped_but_one_answering_pings_stays() {
    let till = Till::start_in(data_dir("idle"), |config| config.idle_timeout = Duration::from_millis(600));
    let url = till.url();
    let mut lively = Phone::connect(&url).expect("connect");
    let lively_id = till.connected().id;
    let silent = Phone::connect(&url).expect("connect");
    let silent_id = till.connected().id;
    // `lively` keeps reading, so its WebSocket library answers the till's pings.
    assert!(lively.drain(Duration::from_millis(1500)).is_empty());
    assert_eq!(till.disconnected().id, silent_id);
    assert_eq!(till.link().phones().iter().map(|phone| phone.id).collect::<Vec<_>>(), [lively_id]);
    drop(silent);
}

#[test]
fn stopping_says_goodbye_and_a_restart_keeps_pairing_and_names() {
    let dir = data_dir("restart");
    let mut till = Till::start_in(dir.clone(), |_| {});
    let pairing = till.link().pairing();
    let status = till.link().status();
    till.link().send_customer_name("+998901234567", "Aziza").expect("store name");
    let mut phone = Phone::connect(&pairing.url).expect("connect");
    till.connected();
    phone.calls(json!([live_call("c1", "+998901234567", "in", "ringing", 1_000)]));
    till.call();

    till.stop();
    // The last events were delivered before stop() returned, then the stream ended.
    let rest: Vec<LinkEvent> = till.events.try_iter().collect();
    assert!(rest.iter().any(|event| matches!(event, LinkEvent::Call { change: CallChange::Ended, call } if call.id == "c1")));
    assert!(rest.iter().any(|event| matches!(event, LinkEvent::PhoneDisconnected(_))));
    assert!(rest.iter().any(|event| matches!(event, LinkEvent::Status(status) if !status.listening)));
    assert!(matches!(till.events.recv_timeout(Duration::from_millis(100)), Err(RecvTimeoutError::Disconnected)));
    // The phone got a proper close ("going away"), so it simply reconnects later.
    let deadline = Instant::now() + WAIT;
    loop {
        match phone.socket.read() {
            Ok(Message::Close(Some(frame))) => {
                assert_eq!(frame.code, CloseCode::Away);
                break;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(error)) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(error) => panic!("expected a close frame, got {error}"),
        }
        assert!(Instant::now() < deadline, "no close frame");
    }

    // Same folder, same ports: same QR, the phone's saved URL works, names are kept.
    let again = Till::start_in(dir, |config| {
        config.port = status.port;
        config.discovery_port = status.discovery_port;
    });
    assert_eq!(again.link().pairing(), pairing);
    assert_eq!(again.link().customer_name("998901234567").as_deref(), Some("Aziza"));
    let _phone = Phone::connect(&pairing.url).expect("reconnect after restart");
    again.connected();
}

#[test]
fn a_busy_port_is_reported_and_taken_once_free() {
    let blocker = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("blocker");
    let port = blocker.local_addr().expect("address").port();
    let till = Till::start_in(data_dir("busy"), |config| config.port = port);
    let status = till.link().status();
    assert!(!status.listening && status.discovery, "{status:?}");
    assert!(status.error.as_deref().is_some_and(|error| error.contains(&port.to_string())), "{status:?}");
    // While another program owns the WebSocket port, discovery does not send phones there.
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("udp");
    udp.set_read_timeout(Some(Duration::from_millis(400))).expect("timeout");
    let request = json!({ "type": "operator_discover", "id": till.settings.id, "nonce": "n" }).to_string();
    udp.send_to(request.as_bytes(), (Ipv4Addr::LOCALHOST, status.discovery_port)).expect("send");
    assert!(udp.recv_from(&mut [0u8; 512]).is_err());

    drop(blocker);
    let event = till.wait_for("listening", Duration::from_secs(8), |event| matches!(event, LinkEvent::Status(status) if status.listening));
    let LinkEvent::Status(status) = event else { unreachable!() };
    assert_eq!((status.port, status.error), (port, None));
    let _phone = Phone::connect(&till.url()).expect("connect once listening");
    till.connected();
}

/// Reads an HTTP response head byte by byte.
fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).expect("response head");
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}

#[test]
fn okhttp_handshake_and_ping_are_answered() {
    let till = Till::start("okhttp");
    let port = till.link().status().port;
    // What OkHttp (the Android app's WebSocket client) sends, deflate offer included.
    let request = |token: &str| {
        format!(
            "GET /?token={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Extensions: permessage-deflate\r\nAccept-Encoding: gzip\r\nUser-Agent: okhttp/4.12.0\r\n\r\n"
        )
    };
    let mut refused = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    refused.set_read_timeout(Some(WAIT)).expect("timeout");
    refused.write_all(request("wrong").as_bytes()).expect("request");
    assert!(read_head(&mut refused).starts_with("HTTP/1.1 401 Unauthorized\r\n"));

    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(WAIT)).expect("timeout");
    stream.write_all(request(&till.settings.token).as_bytes()).expect("request");
    let head = read_head(&mut stream);
    let lower = head.to_ascii_lowercase();
    assert!(head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"), "{head}");
    // OkHttp checks these three; without an extensions header it does not compress.
    assert!(lower.contains("\r\nconnection: upgrade\r\n") && lower.contains("\r\nupgrade: websocket\r\n"), "{head}");
    assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{head}");
    assert!(!lower.contains("sec-websocket-extensions"), "{head}");
    till.connected();
    // OkHttp pings every 20 s and gives up on the till when a pong is late.
    stream.write_all(&[0x89, 0x80, 1, 2, 3, 4]).expect("masked empty ping");
    let mut pong = [0u8; 2];
    stream.read_exact(&mut pong).expect("pong");
    assert_eq!(pong, [0x8A, 0x00]);
}

#[test]
fn outgoing_messages_are_validated() {
    let till = Till::start("validate");
    let link = till.link();
    assert!(link.send_customer_name("", "Aziza").is_err());
    assert!(link.send_customer_name("+998901234567", "   ").is_err());
    assert!(link.send_customer_name("+998901234567", &"x".repeat(241)).is_err());
    for (number, order) in [("<img>", 42), ("+", 42), ("   ", 42), ("998901234567", 0), ("998901234567", 1 << 53)] {
        assert!(!link.send_order_created(number, order), "{number} {order}");
    }
    assert!(link.send_order_created("998901234567", 42), "valid even with no phone connected");
    // One stored name for every spelling of a number.
    link.send_customer_name("+998 90 123 45 67", " Aziza ").expect("store name");
    assert_eq!(link.customer_name("901234567").as_deref(), Some("Aziza"));
    let names: Value = serde_json::from_slice(&fs::read(till.dir.join("operator-calls/customer-names.json")).expect("names file")).expect("names JSON");
    assert_eq!(names, json!({ "998901234567": "Aziza" }));
}
