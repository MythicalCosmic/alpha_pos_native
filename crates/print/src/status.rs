//! Real-time status requests (DLE EOT n) and their one-byte replies.

use std::time::Duration;

use crate::printer::{PrintError, Status};
use crate::transport::Link;

/// How long to wait for each status reply.
pub(crate) const REPLY_TIMEOUT: Duration = Duration::from_millis(800);

/// Asks the printer for its status: DLE EOT 1 (printer), 2 (offline cause)
/// and 4 (paper sensor). A printer that does not answer the first request
/// is reported as [`Status::Unknown`].
pub(crate) fn query(link: &mut dyn Link, what: &str) -> Result<Status, PrintError> {
    // Throw away anything the printer sent on its own (automatic status).
    for _ in 0..64 {
        match link.read_byte(Duration::from_millis(30)) {
            Ok(Some(_)) => continue,
            _ => break,
        }
    }
    let mut ask = |n: u8| -> Result<Option<u8>, PrintError> {
        link.send(&[0x10, 0x04, n]).map_err(|e| PrintError::from_io(what, e))?;
        link.read_byte(REPLY_TIMEOUT).map_err(|e| PrintError::from_io(what, e))
    };
    let printer = ask(1)?;
    if printer.is_none() {
        return Ok(Status::Unknown);
    }
    let offline = ask(2)?;
    let paper = ask(4)?;
    Ok(parse(printer, offline, paper))
}

/// A status reply always has bit 1 and bit 4 set and bits 0 and 7 clear.
fn valid(byte: u8) -> bool {
    byte & 0b1001_0011 == 0b0001_0010
}

/// Combines the replies to DLE EOT 1, 2 and 4 into one status, the most
/// serious first: cover open, paper out, offline, paper low, ready.
pub(crate) fn parse(printer: Option<u8>, offline: Option<u8>, paper: Option<u8>) -> Status {
    let printer = printer.filter(|&b| valid(b));
    let offline = offline.filter(|&b| valid(b));
    let paper = paper.filter(|&b| valid(b));
    if printer.is_none() && offline.is_none() && paper.is_none() {
        return Status::Unknown;
    }
    let has = |byte: Option<u8>, mask: u8| byte.is_some_and(|b| b & mask != 0);
    if has(offline, 0x04) {
        Status::CoverOpen
    } else if has(paper, 0x60) || has(offline, 0x20) {
        Status::PaperOut
    } else if has(printer, 0x08) || has(offline, 0x40) {
        Status::Offline
    } else if has(paper, 0x0C) {
        Status::PaperLow
    } else {
        Status::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_replies() {
        // 0x12 / 0x12 / 0x12: everything fine.
        assert_eq!(parse(Some(0x12), Some(0x12), Some(0x12)), Status::Ready);
        // Paper near end (bits 2 and 3 of DLE EOT 4).
        assert_eq!(parse(Some(0x12), Some(0x12), Some(0x1E)), Status::PaperLow);
        // Paper end (bits 5 and 6), which also makes the printer offline.
        assert_eq!(parse(Some(0x1A), Some(0x32), Some(0x72)), Status::PaperOut);
        // Cover open (bit 2 of DLE EOT 2) wins over everything else.
        assert_eq!(parse(Some(0x1A), Some(0x36), Some(0x72)), Status::CoverOpen);
        // Offline because of an error.
        assert_eq!(parse(Some(0x1A), Some(0x52), Some(0x12)), Status::Offline);
        // Garbage or silence.
        assert_eq!(parse(Some(0xFF), None, Some(0x00)), Status::Unknown);
        assert_eq!(parse(None, None, None), Status::Unknown);
        // Only some replies arrived.
        assert_eq!(parse(Some(0x16), None, None), Status::Ready);
    }
}
