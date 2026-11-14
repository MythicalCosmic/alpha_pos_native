//! Live call tracking.
//!
//! Protocol 3 phones send their whole call list (`call_state`) on every
//! change; protocol 2 phones only say `call_start` / `call_end`. Both are
//! turned into one model here: per call id, "started", "updated" and "ended"
//! changes, plus the list of calls currently live on each phone.
//!
//! Calls are remembered by id across connections (the phone's ids are UUIDs),
//! so a phone that reconnects and replays its recent ended calls does not
//! announce them again.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::event::{Call, CallChange, CallState, Direction, PhoneId, Role};
use crate::wire::WireCall;

/// Calls no phone lists any more are forgotten this long after they were last listed.
const MEMORY_MS: u64 = 15 * 60_000;
/// Hard cap on remembered calls, against a phone that floods new ids.
const MAX_REMEMBERED: usize = 1000;

/// What changed, in order.
pub(crate) type Changes = Vec<(CallChange, Call)>;

#[derive(Default)]
pub(crate) struct Tracker {
    phones: BTreeMap<PhoneId, Tracked>,
    known: HashMap<String, Known>,
    legacy_calls: u64,
}

struct Tracked {
    role: Role,
    /// Ids of the calls live on this phone, in the phone's order.
    live: Vec<String>,
}

struct Known {
    call: Call,
    last_seen_ms: u64,
}

impl Tracker {
    /// A phone connected; it counts as an operator phone until its hello.
    pub(crate) fn connect(&mut self, phone: PhoneId) {
        self.phones.insert(phone, Tracked { role: Role::Operator, live: Vec::new() });
    }

    /// The phone's hello set its role; its live calls take the new role.
    pub(crate) fn set_role(&mut self, phone: PhoneId, role: Role) {
        let Some(tracked) = self.phones.get_mut(&phone) else { return };
        tracked.role = role;
        for id in &tracked.live {
            if let Some(known) = self.known.get_mut(id) {
                known.call.role = role;
            }
        }
    }

    /// Applies a protocol 3 `call_state` snapshot.
    pub(crate) fn snapshot(&mut self, phone: PhoneId, calls: Vec<WireCall>, now: u64) -> Changes {
        let Some(tracked) = self.phones.get_mut(&phone) else { return Vec::new() };
        let role = tracked.role;
        let mut changes = Vec::new();
        let mut live = Vec::new();
        let mut listed = HashSet::new();
        for wire in calls {
            if !listed.insert(wire.id.clone()) {
                continue; // listed twice in one snapshot: the first entry counts
            }
            let is_live = wire.state != CallState::Ended;
            let Some(known) = self.known.get_mut(&wire.id) else {
                let call = new_call(wire, phone, role, now);
                if is_live {
                    live.push(call.id.clone());
                    changes.push((CallChange::Started, call.clone()));
                } else {
                    // Finished before this till saw it: still a recent caller.
                    changes.push((CallChange::Ended, call.clone()));
                }
                self.known.insert(call.id.clone(), Known { call, last_seen_ms: now });
                continue;
            };
            known.last_seen_ms = now;
            let before = known.call.clone();
            let call = &mut known.call;
            call.phone = phone;
            call.role = role;
            call.number = wire.number;
            call.state = wire.state;
            call.since_ms = wire.since_ms;
            // The phone forgets names when its service restarts; keep the one we had.
            if wire.customer_name.is_some() {
                call.customer_name = wire.customer_name;
            }
            match (before.state != CallState::Ended, is_live) {
                (true, true) => {
                    live.push(call.id.clone());
                    if call.differs_from(&before) {
                        changes.push((CallChange::Updated, call.clone()));
                    }
                }
                (true, false) => {
                    call.ended_at_ms = Some(now);
                    changes.push((CallChange::Ended, call.clone()));
                }
                (false, true) => {
                    // Ended here because its phone dropped off; it is still going.
                    call.ended_at_ms = None;
                    live.push(call.id.clone());
                    changes.push((CallChange::Started, call.clone()));
                }
                (false, false) => {}
            }
        }
        let previous = std::mem::replace(&mut tracked.live, live);
        for id in previous.iter().filter(|id| !listed.contains(*id)) {
            if let Some(known) = self.known.get_mut(id) {
                end(&mut known.call, now, &mut changes);
            }
        }
        self.forget_old(now);
        changes
    }

    /// A protocol 2 `call_start`. Every start is a new call (the old till
    /// opened the popup each time); a still-live call with the same number on
    /// that phone ends first.
    pub(crate) fn legacy_start(&mut self, phone: PhoneId, number: String, direction: Direction, test: bool, now: u64) -> Changes {
        let Some(tracked) = self.phones.get_mut(&phone) else { return Vec::new() };
        let mut changes = Vec::new();
        end_legacy(&mut tracked.live, &mut self.known, &number, now, &mut changes);
        self.legacy_calls += 1;
        let call = Call {
            id: format!("legacy-{}-{}", phone.0, self.legacy_calls),
            phone,
            role: tracked.role,
            number,
            direction,
            state: CallState::Active,
            since_ms: now,
            customer_name: None,
            first_seen_ms: now,
            ended_at_ms: None,
            legacy: true,
            test,
        };
        tracked.live.push(call.id.clone());
        changes.push((CallChange::Started, call.clone()));
        self.known.insert(call.id.clone(), Known { call, last_seen_ms: now });
        self.forget_old(now);
        changes
    }

    /// A protocol 2 `call_end` for a number.
    pub(crate) fn legacy_end(&mut self, phone: PhoneId, number: String, test: bool, now: u64) -> Changes {
        let Some(tracked) = self.phones.get_mut(&phone) else { return Vec::new() };
        let mut changes = Vec::new();
        end_legacy(&mut tracked.live, &mut self.known, &number, now, &mut changes);
        if changes.is_empty() {
            // The start came before this till was listening. The number still
            // belongs in the recent callers, as on the old till.
            self.legacy_calls += 1;
            let call = Call {
                id: format!("legacy-{}-{}", phone.0, self.legacy_calls),
                phone,
                role: tracked.role,
                number,
                direction: Direction::Incoming,
                state: CallState::Ended,
                since_ms: now,
                customer_name: None,
                first_seen_ms: now,
                ended_at_ms: Some(now),
                legacy: true,
                test,
            };
            changes.push((CallChange::Ended, call));
        }
        changes
    }

    /// The phone disconnected: its live calls end for this till.
    pub(crate) fn disconnect(&mut self, phone: PhoneId, now: u64) -> Changes {
        let mut changes = Vec::new();
        if let Some(tracked) = self.phones.remove(&phone) {
            for id in &tracked.live {
                if let Some(known) = self.known.get_mut(id) {
                    known.last_seen_ms = now;
                    end(&mut known.call, now, &mut changes);
                }
            }
        }
        changes
    }

    /// Calls live on any phone: active first, then ringing, then waiting;
    /// newest first within each.
    pub(crate) fn live_calls(&self) -> Vec<Call> {
        let mut calls: Vec<Call> = self
            .phones
            .values()
            .flat_map(|tracked| tracked.live.iter())
            .filter_map(|id| self.known.get(id))
            .map(|known| known.call.clone())
            .filter(|call| call.state != CallState::Ended)
            .collect();
        calls.sort_by(|a, b| a.state.rank().cmp(&b.state.rank()).then(b.since_ms.cmp(&a.since_ms)));
        calls
    }

    fn forget_old(&mut self, now: u64) {
        let live: HashSet<&String> = self.phones.values().flat_map(|tracked| tracked.live.iter()).collect();
        self.known.retain(|id, known| live.contains(id) || now.saturating_sub(known.last_seen_ms) < MEMORY_MS);
        if self.known.len() > MAX_REMEMBERED {
            let mut idle: Vec<(u64, String)> =
                self.known.iter().filter(|(id, _)| !live.contains(id)).map(|(id, known)| (known.last_seen_ms, id.clone())).collect();
            idle.sort();
            let excess = self.known.len() - MAX_REMEMBERED;
            for (_, id) in idle.into_iter().take(excess) {
                self.known.remove(&id);
            }
        }
    }
}

fn new_call(wire: WireCall, phone: PhoneId, role: Role, now: u64) -> Call {
    let ended = wire.state == CallState::Ended;
    Call {
        // The phone app's "send test" call uses `test-<time>` ids; real calls are UUIDs.
        test: wire.id.starts_with("test-"),
        id: wire.id,
        phone,
        role,
        number: wire.number,
        direction: wire.direction,
        state: wire.state,
        since_ms: wire.since_ms,
        customer_name: wire.customer_name,
        first_seen_ms: now,
        ended_at_ms: ended.then_some(now),
        legacy: false,
    }
}

/// Marks a live call ended and records the change.
fn end(call: &mut Call, now: u64, changes: &mut Changes) {
    if call.state != CallState::Ended {
        call.state = CallState::Ended;
        call.ended_at_ms = Some(now);
        changes.push((CallChange::Ended, call.clone()));
    }
}

/// Ends the phone's live protocol 2 calls with this number.
fn end_legacy(live: &mut Vec<String>, known: &mut HashMap<String, Known>, number: &str, now: u64, changes: &mut Changes) {
    live.retain(|id| match known.get_mut(id) {
        Some(entry) if entry.call.legacy && entry.call.number == number => {
            end(&mut entry.call, now, changes);
            false
        }
        Some(_) => true,
        None => false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const P1: PhoneId = PhoneId(1);
    const P2: PhoneId = PhoneId(2);

    fn wire(id: &str, number: &str, state: CallState) -> WireCall {
        WireCall { id: id.into(), number: number.into(), direction: Direction::Incoming, state, since_ms: 1000, customer_name: None }
    }

    fn summary(changes: &Changes) -> Vec<(CallChange, String, CallState)> {
        changes.iter().map(|(change, call)| (*change, call.id.clone(), call.state)).collect()
    }

    #[test]
    fn snapshot_changes() {
        let mut tracker = Tracker::default();
        tracker.connect(P1);
        let changes = tracker.snapshot(P1, vec![wire("a", "+998901234567", CallState::Ringing)], 10);
        assert_eq!(summary(&changes), [(CallChange::Started, "a".into(), CallState::Ringing)]);
        // Same snapshot again: nothing new.
        assert!(tracker.snapshot(P1, vec![wire("a", "+998901234567", CallState::Ringing)], 11).is_empty());
        let mut named = wire("a", "+998901234567", CallState::Active);
        named.customer_name = Some("Aziza".into());
        let changes = tracker.snapshot(P1, vec![named, wire("b", "+998931112233", CallState::Waiting)], 12);
        assert_eq!(summary(&changes), [(CallChange::Updated, "a".into(), CallState::Active), (CallChange::Started, "b".into(), CallState::Waiting)]);
        assert_eq!(tracker.live_calls().iter().map(|call| call.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // "a" ends, "b" vanishes from the list: both end.
        let changes = tracker.snapshot(P1, vec![wire("a", "+998901234567", CallState::Ended)], 13);
        assert_eq!(summary(&changes), [(CallChange::Ended, "a".into(), CallState::Ended), (CallChange::Ended, "b".into(), CallState::Ended)]);
        assert_eq!(changes[0].1.customer_name.as_deref(), Some("Aziza"));
        assert_eq!(changes[0].1.ended_at_ms, Some(13));
        assert!(tracker.live_calls().is_empty());
        // The phone keeps listing the ended call: no repeats.
        assert!(tracker.snapshot(P1, vec![wire("a", "+998901234567", CallState::Ended)], 14).is_empty());
    }

    #[test]
    fn reconnect_does_not_repeat_finished_calls() {
        let mut tracker = Tracker::default();
        tracker.connect(P1);
        tracker.snapshot(P1, vec![wire("done", "+998901234567", CallState::Ended), wire("live", "+998931112233", CallState::Active)], 10);
        let changes = tracker.disconnect(P1, 20);
        assert_eq!(summary(&changes), [(CallChange::Ended, "live".into(), CallState::Ended)]);
        tracker.connect(P2);
        let changes = tracker.snapshot(P2, vec![wire("done", "+998901234567", CallState::Ended), wire("live", "+998931112233", CallState::Active)], 30);
        assert_eq!(summary(&changes), [(CallChange::Started, "live".into(), CallState::Active)]);
        assert_eq!(changes[0].1.phone, P2);
        assert_eq!(changes[0].1.first_seen_ms, 10);
    }

    #[test]
    fn legacy_calls() {
        let mut tracker = Tracker::default();
        tracker.connect(P1);
        let started = tracker.legacy_start(P1, "+998901234567".into(), Direction::Outgoing, false, 10);
        assert_eq!(started.len(), 1);
        assert!(started[0].1.legacy && started[0].1.state == CallState::Active);
        // A second start for the same number replaces the first call.
        let again = tracker.legacy_start(P1, "+998901234567".into(), Direction::Incoming, false, 11);
        assert_eq!(again.iter().map(|(change, _)| *change).collect::<Vec<_>>(), [CallChange::Ended, CallChange::Started]);
        let ended = tracker.legacy_end(P1, "+998901234567".into(), false, 12);
        assert_eq!(summary(&ended), [(CallChange::Ended, again[1].1.id.clone(), CallState::Ended)]);
        // An end without a start still reports the number.
        let orphan = tracker.legacy_end(P1, "+998931112233".into(), false, 13);
        assert_eq!(orphan.len(), 1);
        assert_eq!(orphan[0].1.number, "+998931112233");
        assert!(tracker.live_calls().is_empty());
    }

    #[test]
    fn roles_follow_the_hello() {
        let mut tracker = Tracker::default();
        tracker.connect(P1);
        tracker.snapshot(P1, vec![wire("a", "+998901234567", CallState::Ringing)], 10);
        tracker.set_role(P1, Role::Cashier);
        assert_eq!(tracker.live_calls()[0].role, Role::Cashier);
    }
}
