//! The owner's sales reports in Telegram, as Smart POS had them: a private
//! bot paired to one owner (a one-time link), answering /today, /yesterday,
//! /week, /cashiers, /orders, /export, /status and /help, and sending the
//! finished business day's report every morning.
//!
//! Unlike Smart POS there is no local archive to keep in sync: every report
//! is worked out from the till's own orders when it is asked for.

pub mod bot;
pub mod format;
pub mod report;
pub mod telegram;

pub use bot::{Bot, BotConfig, BotEvent, OrderSource, Owner, new_pairing};
pub use report::Day;
