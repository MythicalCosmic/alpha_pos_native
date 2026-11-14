//! Windows-only printing: the print spooler (RAW data and printing through
//! the printer's own driver), USB printing devices and serial ports opened
//! directly, and discovery. Every `unsafe` call lives in this folder behind
//! small safe functions.

pub(crate) mod discover;
pub(crate) mod gdi;
pub(crate) mod port;
pub(crate) mod setup;
pub(crate) mod spooler;
mod util;
