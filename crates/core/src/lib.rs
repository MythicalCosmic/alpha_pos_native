//! Alpha POS rules that do not depend on the screen: money, what a scan
//! means, the till's data shapes and the order ticket.

pub mod model;
pub mod money;
pub mod report;
pub mod scan;
pub mod split;
pub mod tender;
pub mod ticket;
pub mod time;

pub use money::Money;
