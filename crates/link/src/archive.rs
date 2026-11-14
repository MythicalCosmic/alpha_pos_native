//! The till's durable copy of the phones' finished calls, plus the customer
//! names the till has learned.
//!
//! Same layout as the old till (`src-electron/operator-call-archive.ts`), so a
//! data folder written by Smart POS can be used as is:
//!
//! ```text
//! <data dir>/operator-calls/records/<sha256 of call id>.json   one file per call, replaced on update
//! <data dir>/operator-calls/customer-names.json                {"998901234567": "Aziza", …}
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use log::warn;
use serde_json::{Map, Value};

use crate::event::Direction;
use crate::util::{js_len, js_trim, positive_ms, safe_integer, sha256_hex, write_atomically};
use crate::wire::{MAX_ID_LENGTH, MAX_LEGACY_PHONE_LENGTH, parse_direction};

/// A finished call from a phone's ledger (`call_record` frames).
///
/// The phone builds it from Android's call log and keeps improving it: each
/// change (outcome, callback, order link, customer name) bumps `revision` and
/// is sent again until the till acknowledges that revision.
#[derive(Clone, Debug, PartialEq)]
pub struct CallRecord {
    /// Stable id: `<phone install id>-<Android call-log row id>`.
    pub id: String,
    /// The other party's number as Android logged it; empty when hidden.
    pub number: String,
    /// Incoming or outgoing.
    pub direction: Direction,
    /// Phone clock, Unix ms.
    pub started_at_ms: u64,
    /// Phone clock, Unix ms; unknown when the phone did not observe the hang-up.
    pub ended_at_ms: Option<u64>,
    /// Bumped by the phone on every change; a lower revision never replaces a higher one.
    pub revision: Option<u64>,
    /// The name stored with the record (the till's own name for the number wins).
    pub customer_name: Option<String>,
    /// The whole record as stored, including the many fields this crate does
    /// not interpret, for example `outcome` (`answered`, `missed`, `rejected`,
    /// `blocked`, `unconfirmed`, `unknown`), `answeredAt`, `talkSeconds`,
    /// `ringSeconds`, `ringDurationSeconds`, `missedWhileBusy`, `busyWith`,
    /// `closed`, `shiftIndex`, `callIndexToday`, `missedToday`, `orderId`,
    /// `orderAt`, `callbackAttempts`, `callbackConnected`, `resolvedBy`,
    /// `resolvedAt`, `lostAt`, `smsSentAt`.
    pub fields: Map<String, Value>,
}

impl CallRecord {
    /// Validates a record like the old till: id 1–160 units, number up to 80,
    /// `in`/`out`, a positive start, an end that is `null` or not before the
    /// start (the field must be present), and a non-negative integer revision
    /// if any. Other fields are kept untouched.
    pub(crate) fn parse(value: &Value) -> Option<CallRecord> {
        let fields = value.as_object()?;
        let id = fields.get("id")?.as_str()?;
        if id.is_empty() || js_len(id) > MAX_ID_LENGTH {
            return None;
        }
        let number = fields.get("phone")?.as_str()?;
        if js_len(number) > MAX_LEGACY_PHONE_LENGTH {
            return None;
        }
        let direction = parse_direction(fields.get("direction")?)?;
        let started = fields.get("startedAt")?;
        let started_at_ms = positive_ms(started)?;
        let ended_at_ms = match fields.get("endedAt")? {
            Value::Null => None,
            ended => {
                if ended.as_f64()? < started.as_f64()? {
                    return None;
                }
                Some(ended.as_f64()? as u64)
            }
        };
        let revision = match fields.get("revision") {
            None => None,
            Some(revision) => Some(u64::try_from(safe_integer(revision)?).ok()?),
        };
        let customer_name = fields.get("customerName").and_then(Value::as_str).map(js_trim).filter(|name| !name.is_empty()).map(str::to_owned);
        Some(CallRecord {
            id: id.to_owned(),
            number: number.to_owned(),
            direction,
            started_at_ms,
            ended_at_ms,
            revision,
            customer_name,
            fields: fields.clone(),
        })
    }

    /// The phone's verdict on the call: `answered`, `missed`, `rejected`,
    /// `blocked`, `unconfirmed` (outgoing, zero seconds) or `unknown`.
    pub fn outcome(&self) -> Option<&str> {
        self.fields.get("outcome")?.as_str()
    }

    /// Conversation length from Android's call log.
    pub fn talk_seconds(&self) -> Option<u64> {
        self.fields.get("talkSeconds")?.as_u64()
    }

    /// The order the till reported for this caller (`order_created`), if linked.
    pub fn order_id(&self) -> Option<String> {
        match self.fields.get("orderId")? {
            Value::String(id) if !id.is_empty() => Some(id.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        }
    }
}

/// The outcome of storing one record.
pub(crate) struct Saved {
    /// The revision to acknowledge.
    pub ack_revision: Option<u64>,
    /// The record as now stored, when the file changed.
    pub changed: Option<CallRecord>,
}

pub(crate) struct Archive {
    records: PathBuf,
    names_file: PathBuf,
    names: BTreeMap<String, String>,
}

impl Archive {
    /// Opens (creating) `<data_dir>/operator-calls`.
    pub(crate) fn open(data_dir: &Path) -> io::Result<Archive> {
        let root = data_dir.join("operator-calls");
        let records = root.join("records");
        fs::create_dir_all(&records)?;
        let names_file = root.join("customer-names.json");
        let names = read_names(&names_file)?;
        Ok(Archive { records, names_file, names })
    }

    fn file(&self, id: &str) -> PathBuf {
        self.records.join(format!("{}.json", sha256_hex(id)))
    }

    /// The stored record object, if a valid one exists.
    fn stored(&self, id: &str) -> Option<Map<String, Value>> {
        let path = self.file(id);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    warn!("cannot read stored call record {}: {error}", path.display());
                }
                return None;
            }
        };
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        CallRecord::parse(&value)?;
        match value {
            Value::Object(fields) => Some(fields),
            _ => None,
        }
    }

    /// Stores a record unless a newer revision is already kept.
    ///
    /// Updates replace the call's file (fields from the phone win over stored
    /// ones; the till's own name for the number wins over both), so callbacks
    /// never create duplicates. When the till already holds a newer revision
    /// it keeps that one and acknowledges the revision the phone sent: the old
    /// till acknowledged its own newer revision instead, which a phone whose
    /// ledger restarted ignores and then resends the record forever.
    pub(crate) fn save(&mut self, record: &CallRecord) -> io::Result<Saved> {
        let previous = self.stored(&record.id);
        let previous_revision =
            previous.as_ref().map_or(0, |fields| fields.get("revision").and_then(safe_integer).and_then(|revision| u64::try_from(revision).ok()).unwrap_or(0));
        if previous.is_some() && previous_revision > record.revision.unwrap_or(0) {
            let ack_revision = record.revision.or(Some(previous_revision));
            return Ok(Saved { ack_revision, changed: None });
        }
        let mut merged = previous.clone().unwrap_or_default();
        for (key, value) in &record.fields {
            merged.insert(key.clone(), value.clone());
        }
        if let Some(name) = self.customer_name(&record.number) {
            merged.insert("customerName".to_owned(), Value::String(name));
        }
        let ack_revision = merged.get("revision").and_then(safe_integer).and_then(|revision| u64::try_from(revision).ok());
        if previous.as_ref() == Some(&merged) {
            return Ok(Saved { ack_revision, changed: None });
        }
        let merged = Value::Object(merged);
        write_atomically(&self.file(&record.id), merged.to_string().as_bytes())?;
        let stored = CallRecord::parse(&merged).unwrap_or_else(|| record.clone());
        Ok(Saved { ack_revision, changed: Some(stored) })
    }

    /// The name the till has for this number.
    pub(crate) fn customer_name(&self, number: &str) -> Option<String> {
        let key = name_key(number);
        if let Some(name) = self.names.get(&key) {
            return Some(name.clone());
        }
        // The old till keyed names by every digit, so `901234567` and
        // `998901234567` were different numbers; look the raw digits up too.
        let digits: String = number.chars().filter(char::is_ascii_digit).collect();
        self.names.get(&digits).cloned()
    }

    /// Remembers a customer's name for the number (written to disk right away).
    pub(crate) fn set_customer_name(&mut self, number: &str, name: &str) -> io::Result<()> {
        let key = name_key(number);
        let name = js_trim(name);
        if key.is_empty() || name.is_empty() || self.names.get(&key).map(String::as_str) == Some(name) {
            return Ok(());
        }
        let mut next = self.names.clone();
        next.insert(key, name.to_owned());
        let map: Map<String, Value> = next.iter().map(|(key, name)| (key.clone(), Value::String(name.clone()))).collect();
        write_atomically(&self.names_file, Value::Object(map).to_string().as_bytes())?;
        self.names = next;
        Ok(())
    }
}

/// The names-file key for a number: its digits, with a leading `00` dropped
/// and `998` added to a bare nine-digit Uzbek number (the phone's own rule),
/// so `+998 90 123 45 67`, `998901234567` and `901234567` share one name.
fn name_key(number: &str) -> String {
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.strip_prefix("00").map(str::to_owned).unwrap_or(digits);
    if digits.len() == 9 { format!("998{digits}") } else { digits }
}

/// Reads the names file; a missing or damaged file means no names yet (it is a
/// cache: the phones and the backend still know the customers).
fn read_names(path: &Path) -> io::Result<BTreeMap<String, String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(names)) => Ok(names
            .into_iter()
            .filter_map(|(key, name)| match name {
                Value::String(name) => Some((key, name)),
                _ => None,
            })
            .collect()),
        _ => {
            warn!("ignoring damaged customer names file {}", path.display());
            Ok(BTreeMap::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(fields: Value) -> CallRecord {
        CallRecord::parse(&fields).unwrap_or_else(|| panic!("invalid test record {fields}"))
    }

    #[test]
    fn record_validation_matches_the_old_till() {
        let base = json!({ "id": "c1", "phone": "+998901234567", "direction": "in", "startedAt": 1000, "endedAt": 4000 });
        assert!(CallRecord::parse(&base).is_some());
        let hidden = json!({ "id": "c1", "phone": "", "direction": "out", "startedAt": 1000, "endedAt": null, "revision": 0 });
        assert!(CallRecord::parse(&hidden).is_some());
        for (key, bad) in [
            ("id", json!("")),
            ("id", json!("x".repeat(161))),
            ("phone", json!("9".repeat(81))),
            ("phone", json!(998)),
            ("direction", json!("both")),
            ("startedAt", json!(0)),
            ("startedAt", json!("1000")),
            ("endedAt", json!(999)),
            ("endedAt", json!("4000")),
            ("revision", json!(-1)),
            ("revision", json!(1.5)),
            ("revision", json!(null)),
        ] {
            let mut fields = base.clone();
            fields[key] = bad.clone();
            assert!(CallRecord::parse(&fields).is_none(), "{key} = {bad}");
        }
        let mut missing_end = base.clone();
        if let Some(fields) = missing_end.as_object_mut() {
            fields.remove("endedAt");
        }
        assert!(CallRecord::parse(&missing_end).is_none());
    }

    #[test]
    fn name_keys_follow_the_phone() {
        assert_eq!(name_key("+998 90 123-45-67"), "998901234567");
        assert_eq!(name_key("901234567"), "998901234567");
        assert_eq!(name_key("00998901234567"), "998901234567");
        assert_eq!(name_key("+7 (495) 123-45-67"), "74951234567");
        assert_eq!(name_key(""), "");
    }

    #[test]
    fn keeps_the_newest_revision_and_merges_fields() {
        let dir = std::env::temp_dir().join(format!("alpha-pos-link-unit-{}-{}", std::process::id(), crate::util::now_ms()));
        let mut archive = Archive::open(&dir).unwrap_or_else(|error| panic!("open: {error}"));
        let first =
            record(json!({ "id": "c1", "phone": "+998901234567", "direction": "in", "startedAt": 1000, "endedAt": 4000, "outcome": "missed", "revision": 1 }));
        let saved = archive.save(&first).unwrap_or_else(|error| panic!("save: {error}"));
        assert_eq!(saved.ack_revision, Some(1));
        assert!(saved.changed.is_some());
        // An unchanged resend is acknowledged without rewriting.
        let again = archive.save(&first).unwrap_or_else(|error| panic!("save: {error}"));
        assert!(again.changed.is_none());
        let second = record(
            json!({ "id": "c1", "phone": "+998901234567", "direction": "in", "startedAt": 1000, "endedAt": 4000, "revision": 2, "callbackAttemptAt": 10_000 }),
        );
        let saved = archive.save(&second).unwrap_or_else(|error| panic!("save: {error}"));
        let stored = saved.changed.unwrap_or_else(|| panic!("revision 2 not stored"));
        assert_eq!(stored.outcome(), Some("missed"), "fields from earlier revisions are kept");
        assert_eq!(stored.fields.get("callbackAttemptAt"), Some(&json!(10_000)));
        // An older revision never overwrites, and its own revision is acknowledged.
        let stale = archive.save(&first).unwrap_or_else(|error| panic!("save: {error}"));
        assert_eq!((stale.ack_revision, stale.changed.is_none()), (Some(1), true));
        assert_eq!(fs::read_dir(dir.join("operator-calls/records")).map(|entries| entries.count()).unwrap_or(0), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
