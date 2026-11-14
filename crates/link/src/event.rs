//! The public data types: phones, live calls and the events the link reports.

use std::fmt;
use std::net::SocketAddr;

use crate::archive::CallRecord;

/// How a paired phone serves this till. The operator chooses it per till in
/// the phone app (`operator_hello.role`); a phone that never says hello is an
/// operator phone, as on the old till.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Takes orders by phone: the old till opened the caller popup for its calls.
    Operator,
    /// Only offers callers' numbers for one-tap entry; never a popup.
    Cashier,
}

impl Role {
    /// The wire name: `"operator"` or `"cashier"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Operator => "operator",
            Role::Cashier => "cashier",
        }
    }
}

/// Who dialled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    /// A customer is calling the cafe (`"in"`).
    Incoming,
    /// The operator is calling out (`"out"`), usually a callback.
    Outgoing,
}

impl Direction {
    /// The wire name: `"in"` or `"out"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Incoming => "in",
            Direction::Outgoing => "out",
        }
    }
}

/// Where a call is, as the phone reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallState {
    /// Incoming and not answered yet.
    Ringing,
    /// In conversation. The phone reports an outgoing call as active from the
    /// moment it is dialled (Android cannot tell when the other side answers).
    Active,
    /// A second caller waiting while the operator talks to someone else.
    Waiting,
    /// Over. The phone keeps ended calls in its list for ten minutes (at most five).
    Ended,
}

impl CallState {
    /// The wire name: `"ringing"`, `"active"`, `"waiting"` or `"ended"`.
    pub fn as_str(self) -> &'static str {
        match self {
            CallState::Ringing => "ringing",
            CallState::Active => "active",
            CallState::Waiting => "waiting",
            CallState::Ended => "ended",
        }
    }

    /// Display order of current calls: active first, then ringing, then waiting.
    pub(crate) fn rank(self) -> u8 {
        match self {
            CallState::Active => 0,
            CallState::Ringing => 1,
            CallState::Waiting => 2,
            CallState::Ended => 3,
        }
    }
}

/// One phone connection. A phone that reconnects gets a new id (the protocol
/// carries no phone identity), shown as `p1`, `p2`, … like the old till's
/// `source` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PhoneId(pub(crate) u64);

impl PhoneId {
    /// The connection counter behind the id.
    pub fn number(self) -> u64 {
        self.0
    }
}

impl fmt::Display for PhoneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "p{}", self.0)
    }
}

/// A connected, authenticated phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneInfo {
    /// This connection's id.
    pub id: PhoneId,
    /// The phone's LAN address.
    pub address: SocketAddr,
    /// [`Role::Operator`] until the phone's hello says otherwise.
    pub role: Role,
    /// 2 until the phone says hello; the current Android app speaks 3.
    pub protocol: u32,
    /// The phone app's name and version from its hello, e.g.
    /// `"Smart POS Operator 2.2.1"`; empty until then.
    pub app: String,
    /// When the connection was accepted (this computer's clock, Unix ms).
    pub connected_at_ms: u64,
}

/// A call in progress (or just finished) on one phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// The phone's id for the call (a UUID). `test-…` for the phone app's
    /// "Sinov yuborish" test call; `legacy-…` for calls made up from a
    /// protocol 2 phone's `call_start`/`call_end` frames.
    pub id: String,
    /// The phone that reported it.
    pub phone: PhoneId,
    /// That phone's role for this till.
    pub role: Role,
    /// The other party's number exactly as Android gave it (usually
    /// `+998901234567`). Empty when the caller hides the number.
    pub number: String,
    /// Incoming or outgoing.
    pub direction: Direction,
    /// Ringing, active, waiting or ended.
    pub state: CallState,
    /// When the call started, on the phone's clock (Unix ms).
    pub since_ms: u64,
    /// The customer's name if the phone knows it (the till sends names back
    /// with [`crate::LinkHandle::send_customer_name`]).
    pub customer_name: Option<String>,
    /// When this till first heard of the call (this computer's clock, Unix ms).
    pub first_seen_ms: u64,
    /// When this till learned the call ended (this computer's clock).
    pub ended_at_ms: Option<u64>,
    /// Reported through protocol 2 frames. The old till always opened the
    /// caller popup for these, whatever page the cashier was on.
    pub legacy: bool,
    /// The phone app's test call; its number is `+998900000000`.
    pub test: bool,
}

impl Call {
    /// Whether anything the cashier sees changed.
    pub(crate) fn differs_from(&self, other: &Call) -> bool {
        self.state != other.state || self.number != other.number || self.customer_name != other.customer_name
    }
}

/// What happened to a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallChange {
    /// The till sees the call live for the first time. Also sent again when a
    /// phone reconnects while the call is still going.
    Started,
    /// The state (ringing → active, waiting → active), number or customer name changed.
    Updated,
    /// The call ended, disappeared from its phone's list, or its phone
    /// disconnected. Can be the first event for a call that finished shortly
    /// before the phone connected: use it to fill the recent-callers list.
    Ended,
}

/// Whether the till is reachable for phones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkStatus {
    /// The WebSocket port is bound and accepting phones.
    pub listening: bool,
    /// The UDP discovery port is bound.
    pub discovery: bool,
    /// The WebSocket port in use (the configured one until it is bound).
    pub port: u16,
    /// The UDP discovery port in use.
    pub discovery_port: u16,
    /// Why a port is unavailable. The link keeps retrying every five seconds.
    pub error: Option<String>,
}

/// Something the cashier's screen may need to react to. Delivered in order on
/// one background thread.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// The listening state changed (see [`LinkStatus`]).
    Status(LinkStatus),
    /// A phone connected with the right pairing token.
    PhoneConnected(PhoneInfo),
    /// The phone said hello or changed its role for this till.
    PhoneUpdated(PhoneInfo),
    /// The connection is gone (closed, silent too long, or the link stopped).
    /// Its live calls were reported [`CallChange::Ended`] just before.
    PhoneDisconnected(PhoneInfo),
    /// A live call started, changed or ended.
    Call {
        /// What happened.
        change: CallChange,
        /// The call as it is now.
        call: Call,
    },
    /// A finished call's record was stored in the archive and acknowledged
    /// (new, or a newer revision such as a later callback). Not repeated for
    /// unchanged resends.
    CallRecord {
        /// The phone that sent it.
        phone: PhoneId,
        /// The record as stored.
        record: CallRecord,
    },
}
