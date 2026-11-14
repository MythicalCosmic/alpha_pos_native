//! The till side of the operator phone link.
//!
//! The cafe's call operators run the "Smart POS Operator" Android app. It
//! pairs with a till over the LAN and reports phone calls, so the cashier
//! sees who is calling and can look the customer up. This crate is the
//! till's half of that link, compatible with the existing Android app (2.2.x)
//! and with what the old Electron till (Smart POS 0.0.17) did.
//!
//! # The protocol
//!
//! * **Pairing.** The till shows a QR with
//!   `{"version":2,"id":<till id>,"name":<till name>,"url":"ws://<LAN IP>:8765?token=<secret>","discoveryPort":8766}`
//!   ([`Pairing::qr_text`]). The id and secret are permanent
//!   ([`LinkSettings`]), so a phone scans once. Old phones may hold a bare
//!   `ws://…?token=…` URL; that still works.
//! * **Connection.** The phone is the WebSocket client and keeps one
//!   connection per paired till, reconnecting with 1, 2, 4 … 30 s back-off and
//!   pinging every 20 s. The till accepts any path and checks the `token`
//!   query parameter; a wrong token gets HTTP 401.
//! * **Discovery.** While it cannot connect, the phone broadcasts
//!   `{"type":"operator_discover","id":<till id>,"nonce":…}` to UDP 8766 every
//!   30 s; the till answers `{"type":"operator_discovered","id":…,"nonce":…,"port":8765}`
//!   and the phone reconnects to the address the answer came from (port 8765).
//! * **Phone → till** (JSON text frames): `operator_hello {protocol: 3, role, app}`
//!   right after connecting and when its role for this till changes;
//!   `call_state {calls: [{id, phone, direction, state, since, customerName?}]}`
//!   with the whole current list (live calls plus calls ended in the last ten
//!   minutes, at most ten entries) on every change; `call_record {record}` for
//!   finished calls from its ledger until acknowledged; and, to operator tills
//!   only, the protocol 2 `call_start {phone, direction}` / `call_end {phone}`,
//!   which the till ignores once the phone said hello.
//! * **Till → phone:** `call_record_ack {id, revision}`, `customer_name {phone, name}`
//!   and `order_created {phone, orderId, at}`.
//!
//! # Use
//!
//! ```no_run
//! use alpha_pos_link::{LinkConfig, LinkEvent, LinkSettings};
//!
//! let dir = std::path::Path::new(r"C:\ProgramData\AlphaPOS");
//! let settings = LinkSettings::load_or_create(dir)?;
//! let config = LinkConfig::new(&settings, alpha_pos_link::computer_name(), dir);
//! let qr = config.pairing().qr_text(); // show it on the till's screen
//! let link = alpha_pos_link::start(config, |event| match event {
//!     LinkEvent::Call { change, call } => println!("{change:?} {} {:?}", call.number, call.state),
//!     other => println!("{other:?}"),
//! })?;
//! // … later, after a customer lookup or a saved order:
//! link.send_customer_name("+998901234567", "Aziza")?;
//! link.send_order_created("998901234567", 42);
//! link.stop();
//! # Ok::<(), std::io::Error>(())
//! ```

#![warn(missing_docs)]

mod archive;
mod calls;
mod config;
mod event;
mod server;
mod util;
mod wire;

pub use archive::CallRecord;
pub use config::{DEFAULT_DISCOVERY_PORT, DEFAULT_PORT, LinkConfig, LinkSettings, Pairing, computer_name};
pub use event::{Call, CallChange, CallState, Direction, LinkEvent, LinkStatus, PhoneId, PhoneInfo, Role};
pub use server::{LinkHandle, start};
