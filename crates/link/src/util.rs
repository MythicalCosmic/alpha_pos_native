//! Small helpers shared by the modules: wall-clock time, the JavaScript string
//! rules the old till validated with, randomness, and crash-safe file writes.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// `Number.MAX_SAFE_INTEGER`: the largest integer JavaScript (the phone's JSON
/// peer in the old till) represents exactly.
pub(crate) const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Milliseconds since the Unix epoch on this computer's clock.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)).unwrap_or(0)
}

/// Locks a mutex, carrying on with the data if another thread panicked while
/// holding it (the state stays usable; nothing here is left half-written).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// JavaScript `string.length`: UTF-16 code units. The phone and the old till
/// both measure limits this way.
pub(crate) fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The characters JavaScript's `\s` and `String.prototype.trim` treat as space.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | ' '
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// JavaScript `string.trim()`.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `Number.isSafeInteger(value)` for a JSON value, returning the integer.
pub(crate) fn safe_integer(value: &Value) -> Option<i64> {
    let number = value.as_number()?;
    let limit = MAX_SAFE_INTEGER as i64;
    if let Some(integer) = number.as_i64() {
        return (-limit..=limit).contains(&integer).then_some(integer);
    }
    if number.as_u64().is_some() {
        // Above i64::MAX, so far above the safe range.
        return None;
    }
    let float = number.as_f64()?;
    (float.fract() == 0.0 && float.abs() <= MAX_SAFE_INTEGER as f64).then_some(float as i64)
}

/// A positive millisecond timestamp sent as a JSON number (`typeof x === 'number'`, `x > 0`).
pub(crate) fn positive_ms(value: &Value) -> Option<u64> {
    let ms = value.as_f64()?;
    // Saturating float-to-int conversion; fractions of a millisecond are dropped.
    (ms > 0.0).then_some(ms as u64)
}

/// Lowercase hex of the SHA-256 of `text`'s UTF-8 bytes (Node's
/// `createHash('sha256').update(text).digest('hex')`).
pub(crate) fn sha256_hex(text: &str) -> String {
    hex(Sha256::digest(text.as_bytes()).as_slice())
}

/// Lowercase hex digits of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    out
}

/// Fills `buffer` from the operating system's secure random source.
pub(crate) fn random_bytes(buffer: &mut [u8]) -> io::Result<()> {
    getrandom::fill(buffer).map_err(|error| io::Error::other(format!("no secure random source: {error}")))
}

/// A random version 4 UUID in its usual lowercase text form (what Node's
/// `crypto.randomUUID()` produced for the old till's id).
pub(crate) fn random_uuid() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    random_bytes(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let text = hex(&bytes);
    Ok(format!("{}-{}-{}-{}-{}", &text[..8], &text[8..12], &text[12..16], &text[16..20], &text[20..]))
}

/// Writes a file so that a crash or power cut leaves either the old or the
/// new contents, never a torn file: write a temporary sibling, flush it to
/// disk, then rename it over the target.
pub(crate) fn write_atomically(path: &Path, contents: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file_name = path.file_name().and_then(|name| name.to_str()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "file path has no name"))?;
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_file_name(format!("{file_name}.{}-{unique}-{}.tmp", std::process::id(), now_ms()));
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_string_rules() {
        assert_eq!(js_len("abc"), 3);
        // One astral character is two UTF-16 units, as in JavaScript.
        assert_eq!(js_len("\u{1F600}"), 2);
        assert_eq!(js_trim("\u{FEFF} +998 \u{3000}\n"), "+998");
        assert!(!is_js_space('\u{0085}'));
    }

    #[test]
    fn safe_integers_match_javascript() {
        assert_eq!(safe_integer(&serde_json::json!(3)), Some(3));
        assert_eq!(safe_integer(&serde_json::json!(3.0)), Some(3));
        assert_eq!(safe_integer(&serde_json::json!(3.5)), None);
        assert_eq!(safe_integer(&serde_json::json!("3")), None);
        assert_eq!(safe_integer(&serde_json::json!(9_007_199_254_740_992_u64)), None);
    }

    #[test]
    fn sha256_matches_node() {
        // printf '%s' call-1 | sha256sum
        assert_eq!(sha256_hex("call-1"), "5d7963c4f471e142f5a72214a9666fb164718f9ba1066a7862ac1c5041887940");
        assert_eq!(sha256_hex(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn uuid_shape() {
        let id = random_uuid().unwrap_or_default();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
