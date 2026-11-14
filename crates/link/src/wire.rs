//! The JSON frames exchanged with the phone.
//!
//! Validation follows the old till exactly (`src-electron/operator-protocol.ts`
//! in Smart POS): unknown fields are ignored, and one invalid entry rejects the
//! whole frame so malformed data never reaches the screen. Limits are counted
//! in UTF-16 units and spaces trimmed the JavaScript way, as the phone and the
//! old till do.

use serde_json::{Map, Value, json};

use crate::archive::CallRecord;
use crate::event::{CallState, Direction, Role};
use crate::util::{is_js_space, js_len, js_trim, positive_ms, safe_integer};

/// Oldest protocol a hello may announce. Protocol 2 phones never send hello.
pub(crate) const MIN_HELLO_PROTOCOL: i64 = 3;
/// Newest protocol a hello may announce; anything above is rejected as bogus.
pub(crate) const MAX_HELLO_PROTOCOL: i64 = 1000;
/// A `call_state` snapshot lists at most this many calls (current + recently ended).
pub(crate) const MAX_LIVE_CALLS: usize = 10;
/// Number limit in `call_state` entries and `order_created`.
const MAX_PHONE_LENGTH: usize = 40;
/// Number limit in the protocol 2 frames, call records and `customer_name`.
pub(crate) const MAX_LEGACY_PHONE_LENGTH: usize = 80;
/// Call id limit.
pub(crate) const MAX_ID_LENGTH: usize = 160;
/// Customer name limit.
pub(crate) const MAX_NAME_LENGTH: usize = 240;
/// App name limit in the hello.
const MAX_APP_LENGTH: usize = 120;
/// Largest discovery request answered, in bytes.
const MAX_DISCOVERY_REQUEST: usize = 1024;
/// Longest discovery nonce accepted.
const MAX_NONCE_LENGTH: usize = 128;

/// One entry of a phone's `call_state` snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WireCall {
    pub id: String,
    /// Trimmed; empty means a hidden number.
    pub number: String,
    pub direction: Direction,
    pub state: CallState,
    pub since_ms: u64,
    /// Trimmed and never empty.
    pub customer_name: Option<String>,
}

/// A validated phone → till frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PhoneFrame {
    /// `{"type":"operator_hello","protocol":3,"role":"operator"|"cashier","app":"…"}`:
    /// sent after connecting and whenever the role for this till changes.
    Hello { protocol: u32, role: Role, app: String },
    /// `{"type":"call_state","calls":[…]}`: the phone's full current list, sent on every change.
    CallState(Vec<WireCall>),
    /// `{"type":"call_record","record":{…}}`: a finished call from the phone's ledger.
    CallRecord(CallRecord),
    /// Protocol 2 `{"type":"call_start","phone":"…","direction":"in"|"out"}`.
    LegacyStart { number: String, direction: Direction, test: bool },
    /// Protocol 2 `{"type":"call_end","phone":"…"}`; very old phones attached a record.
    LegacyEnd { number: String, record: Option<CallRecord>, test: bool },
}

/// Parses one phone → till text frame; `None` for anything malformed or unknown.
pub(crate) fn parse_phone_frame(text: &str) -> Option<PhoneFrame> {
    let value: Value = serde_json::from_str(text).ok()?;
    let frame = value.as_object()?;
    match frame.get("type").and_then(Value::as_str) {
        Some("call_record") => CallRecord::parse(frame.get("record")?).map(PhoneFrame::CallRecord),
        Some("operator_hello") => parse_hello(frame),
        Some("call_state") => parse_call_state(frame),
        kind => parse_legacy(kind, frame),
    }
}

fn parse_hello(frame: &Map<String, Value>) -> Option<PhoneFrame> {
    let protocol = safe_integer(frame.get("protocol")?)?;
    if !(MIN_HELLO_PROTOCOL..=MAX_HELLO_PROTOCOL).contains(&protocol) {
        return None;
    }
    let role = parse_role(frame.get("role")?)?;
    let app = match frame.get("app") {
        None => String::new(),
        Some(Value::String(app)) if js_len(app) <= MAX_APP_LENGTH => app.clone(),
        Some(_) => return None,
    };
    Some(PhoneFrame::Hello { protocol: u32::try_from(protocol).ok()?, role, app })
}

fn parse_call_state(frame: &Map<String, Value>) -> Option<PhoneFrame> {
    let entries = frame.get("calls")?.as_array()?;
    if entries.len() > MAX_LIVE_CALLS {
        return None;
    }
    let calls = entries.iter().map(parse_live_call).collect::<Option<Vec<_>>>()?;
    Some(PhoneFrame::CallState(calls))
}

fn parse_live_call(value: &Value) -> Option<WireCall> {
    let call = value.as_object()?;
    let id = call.get("id")?.as_str()?;
    if id.is_empty() || js_len(id) > MAX_ID_LENGTH {
        return None;
    }
    let number = call.get("phone")?.as_str()?;
    if !is_phone(number) {
        return None;
    }
    let direction = parse_direction(call.get("direction")?)?;
    let state = match call.get("state")?.as_str()? {
        "ringing" => CallState::Ringing,
        "active" => CallState::Active,
        "waiting" => CallState::Waiting,
        "ended" => CallState::Ended,
        _ => return None,
    };
    let since_ms = positive_ms(call.get("since")?)?;
    let customer_name = match call.get("customerName") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if js_len(name) <= MAX_NAME_LENGTH => Some(js_trim(name)).filter(|name| !name.is_empty()).map(str::to_owned),
        Some(_) => return None,
    };
    Some(WireCall { id: id.to_owned(), number: js_trim(number).to_owned(), direction, state, since_ms, customer_name })
}

fn parse_legacy(kind: Option<&str>, frame: &Map<String, Value>) -> Option<PhoneFrame> {
    let raw = frame.get("phone")?.as_str()?;
    let number = js_trim(raw);
    if number.is_empty() || js_len(raw) > MAX_LEGACY_PHONE_LENGTH {
        return None;
    }
    let number = number.to_owned();
    // The phone's "send test" button marks its protocol 2 frames.
    let test = frame.get("test") == Some(&Value::Bool(true));
    match kind {
        Some("call_start") => {
            let direction = parse_direction(frame.get("direction")?)?;
            Some(PhoneFrame::LegacyStart { number, direction, test })
        }
        Some("call_end") => {
            let record = frame.get("record").and_then(CallRecord::parse);
            Some(PhoneFrame::LegacyEnd { number, record, test })
        }
        _ => None,
    }
}

fn parse_role(value: &Value) -> Option<Role> {
    match value.as_str()? {
        "operator" => Some(Role::Operator),
        "cashier" => Some(Role::Cashier),
        _ => None,
    }
}

pub(crate) fn parse_direction(value: &Value) -> Option<Direction> {
    match value.as_str()? {
        "in" => Some(Direction::Incoming),
        "out" => Some(Direction::Outgoing),
        _ => None,
    }
}

/// Digits with the usual dialling punctuation, at most 40 units; empty means
/// a hidden number (`/^[0-9+*#().\-\s]*$/` on the old till).
pub(crate) fn is_phone(text: &str) -> bool {
    js_len(text) <= MAX_PHONE_LENGTH && text.chars().all(|c| c.is_ascii_digit() || "+*#().-".contains(c) || is_js_space(c))
}

/// `{"type":"customer_name","phone":…,"name":…}`: the phone stores the name,
/// puts it on the call (its next `call_state` carries `customerName`) and on
/// its call records and Telegram reports.
pub(crate) fn customer_name_frame(number: &str, name: &str) -> String {
    json!({ "type": "customer_name", "phone": number, "name": name }).to_string()
}

/// `{"type":"call_record_ack","id":…,"revision":…}`: the phone stops resending
/// that record (revision included when known).
pub(crate) fn record_ack_frame(id: &str, revision: Option<u64>) -> String {
    match revision {
        Some(revision) => json!({ "type": "call_record_ack", "id": id, "revision": revision }),
        None => json!({ "type": "call_record_ack", "id": id }),
    }
    .to_string()
}

/// `{"type":"order_created","phone":…,"orderId":…,"at":…}`: the phone links the
/// order to that number's latest call (within three hours) for its reports.
pub(crate) fn order_created_frame(number: &str, order_id: u64, at_ms: u64) -> String {
    json!({ "type": "order_created", "phone": number, "orderId": order_id, "at": at_ms }).to_string()
}

/// Answers a UDP discovery request meant for this till.
///
/// The phone broadcasts `{"type":"operator_discover","id":<till id>,"nonce":<uuid>}`
/// to port 8766 whenever it cannot connect, and expects
/// `{"type":"operator_discovered","id":…,"nonce":<same>,"port":8765}` back from
/// the till's current address. The reply never contains the pairing token.
pub(crate) fn discovery_reply(packet: &[u8], device_id: &str, port: u16) -> Option<Vec<u8>> {
    if packet.len() > MAX_DISCOVERY_REQUEST {
        return None;
    }
    let value: Value = serde_json::from_str(&String::from_utf8_lossy(packet)).ok()?;
    let request = value.as_object()?;
    if request.get("type")?.as_str()? != "operator_discover" || request.get("id")?.as_str()? != device_id {
        return None;
    }
    let nonce = request.get("nonce")?.as_str()?;
    if nonce.is_empty() || js_len(nonce) > MAX_NONCE_LENGTH {
        return None;
    }
    let reply = json!({ "type": "operator_discovered", "id": device_id, "nonce": nonce, "port": port });
    Some(reply.to_string().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(overrides: Value) -> Value {
        let mut call = json!({
            "id": "call-1", "phone": "+998901234567", "direction": "in", "state": "ringing", "since": 1_758_000_000_000_u64,
        });
        if let (Some(call), Some(overrides)) = (call.as_object_mut(), overrides.as_object()) {
            for (key, value) in overrides {
                call.insert(key.clone(), value.clone());
            }
        }
        call
    }

    fn state(calls: Vec<Value>) -> Option<PhoneFrame> {
        parse_phone_frame(&json!({ "type": "call_state", "calls": calls }).to_string())
    }

    #[test]
    fn hello_keeps_known_fields_only() {
        let parsed = parse_phone_frame(r#"{"type":"operator_hello","protocol":3,"role":"cashier","app":"2.2.0","extra":1}"#);
        assert_eq!(parsed, Some(PhoneFrame::Hello { protocol: 3, role: Role::Cashier, app: "2.2.0".into() }));
        let parsed = parse_phone_frame(r#"{"type":"operator_hello","protocol":4,"role":"operator"}"#);
        assert_eq!(parsed, Some(PhoneFrame::Hello { protocol: 4, role: Role::Operator, app: String::new() }));
    }

    #[test]
    fn hello_rejects_old_or_odd_versions() {
        let long_app = "x".repeat(121);
        for hello in [
            json!({ "protocol": 2, "role": "operator" }),
            json!({ "protocol": "3", "role": "operator" }),
            json!({ "protocol": 3.5, "role": "operator" }),
            json!({ "protocol": 1001, "role": "operator" }),
            json!({ "protocol": 3, "role": "manager" }),
            json!({ "protocol": 3 }),
            json!({ "protocol": 3, "role": "operator", "app": 42 }),
            json!({ "protocol": 3, "role": "operator", "app": null }),
            json!({ "protocol": 3, "role": "operator", "app": long_app }),
        ] {
            let mut frame = hello;
            frame["type"] = json!("operator_hello");
            assert_eq!(parse_phone_frame(&frame.to_string()), None, "{frame}");
        }
    }

    #[test]
    fn call_state_trims_and_drops_unknown_fields() {
        let parsed = state(vec![
            call(json!({ "customerName": "  Aziza ", "secret": "x" })),
            call(json!({ "id": "call-2", "phone": "", "state": "waiting", "customerName": null })),
            call(json!({ "id": "call-3", "direction": "out", "state": "ended", "customerName": "" })),
        ]);
        let Some(PhoneFrame::CallState(calls)) = parsed else { panic!("snapshot rejected") };
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].customer_name.as_deref(), Some("Aziza"));
        assert_eq!(calls[0].since_ms, 1_758_000_000_000);
        assert_eq!((calls[1].number.as_str(), calls[1].state), ("", CallState::Waiting));
        assert_eq!((calls[2].direction, calls[2].customer_name.as_deref()), (Direction::Outgoing, None));
        assert_eq!(state(vec![]), Some(PhoneFrame::CallState(vec![])));
    }

    #[test]
    fn call_state_rejects_any_bad_entry() {
        let too_many = (0..=MAX_LIVE_CALLS).map(|i| call(json!({ "id": format!("c{i}") }))).collect();
        assert_eq!(state(too_many), None);
        for bad in [
            json!({ "id": "" }),
            json!({ "id": "x".repeat(161) }),
            json!({ "phone": "<script>" }),
            json!({ "phone": "9".repeat(41) }),
            json!({ "phone": 998_901_234_567_u64 }),
            json!({ "direction": "both" }),
            json!({ "state": "held" }),
            json!({ "since": "1758000000000" }),
            json!({ "since": 0 }),
            json!({ "customerName": {} }),
            json!({ "customerName": "x".repeat(241) }),
        ] {
            assert_eq!(state(vec![call(bad.clone())]), None, "{bad}");
            assert_eq!(state(vec![call(json!({})), call(bad.clone())]), None, "{bad} among good ones");
        }
        assert_eq!(parse_phone_frame(r#"{"type":"call_state","calls":{"0":{}}}"#), None);
    }

    #[test]
    fn protocol_2_frames() {
        assert_eq!(
            parse_phone_frame(r#"{"type":"call_start","phone":" +998901234567 ","direction":"out"}"#),
            Some(PhoneFrame::LegacyStart { number: "+998901234567".into(), direction: Direction::Outgoing, test: false })
        );
        assert_eq!(
            parse_phone_frame(r#"{"type":"call_end","phone":"+998900000000","test":true}"#),
            Some(PhoneFrame::LegacyEnd { number: "+998900000000".into(), record: None, test: true })
        );
        for bad in [
            "not json",
            "[1,2]",
            r#"{"type":"call_start","phone":" ","direction":"in"}"#,
            r#"{"type":"call_start","phone":{},"direction":"in"}"#,
            r#"{"type":"call_start","phone":"+998901234567","direction":"sideways"}"#,
            r#"{"type":"arbitrary-IPC","phone":"+998901234567"}"#,
            r#"{"type":"call_record"}"#,
        ] {
            assert_eq!(parse_phone_frame(bad), None, "{bad}");
        }
    }

    #[test]
    fn discovery_answers_only_this_till() {
        let request = br#"{"type":"operator_discover","id":"till-1","nonce":"n-1"}"#;
        let reply = discovery_reply(request, "till-1", 8765).and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        assert_eq!(reply, Some(json!({ "type": "operator_discovered", "id": "till-1", "nonce": "n-1", "port": 8765 })));
        assert_eq!(discovery_reply(request, "another-till", 8765), None);
        assert_eq!(discovery_reply(br#"{"type":"operator_discover","id":"till-1","nonce":""}"#, "till-1", 8765), None);
        assert_eq!(discovery_reply(&[b' '; 1025], "till-1", 8765), None);
    }
}
