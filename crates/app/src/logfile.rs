//! The app's log: one text file next to the settings
//! (`%APPDATA%\AlphaPOS-Kassa\logs\alpha-pos.log` on Windows), so a problem
//! on a real till can be read afterwards. The Status page shows where it is.
//!
//! - Every crate logs through the `log` facade and this is the one place
//!   that writes it down: Alpha POS's own lines from INFO up, other
//!   libraries' only from WARN up.
//! - A line repeated back to back (the till PC is off and every poll fails)
//!   is written once, then "(repeated N times)".
//! - At 1 MB the file becomes `alpha-pos.old.log`, so the logs never take
//!   more than about 2 MB.
//! - A crash (panic) is written down with where it happened before the
//!   program ends.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use alpha_pos_core::time;

/// Size at which the file is moved aside.
const LIMIT: u64 = 1024 * 1024;

/// Where the log is written.
pub fn path() -> PathBuf {
    crate::config::dir().join("logs").join("alpha-pos.log")
}

struct Sink {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    /// The last message (without its time), to fold repeats.
    last: String,
    repeats: u32,
}

impl Sink {
    fn open(path: PathBuf) -> Sink {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let file = OpenOptions::new().create(true).append(true).open(&path).ok();
        let size = file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        Sink { path, file, size, last: String::new(), repeats: 0 }
    }

    fn write(&mut self, message: &str) {
        if message == self.last {
            self.repeats += 1;
            return;
        }
        self.flush_repeats();
        self.last = message.to_string();
        let line = format!("{} {message}\n", time::stamp(time::now()));
        self.put(&line);
    }

    fn flush_repeats(&mut self) {
        if self.repeats > 0 {
            let line = format!("{} (repeated {} times)\n", time::stamp(time::now()), self.repeats);
            self.repeats = 0;
            self.put(&line);
        }
    }

    fn put(&mut self, line: &str) {
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
        if self.size + line.len() as u64 > LIMIT {
            self.rotate();
        }
        if let Some(f) = self.file.as_mut()
            && f.write_all(line.as_bytes()).is_ok()
        {
            self.size += line.len() as u64;
        }
    }

    fn rotate(&mut self) {
        self.file = None;
        let old = self.path.with_extension("old.log");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(&self.path, &old);
        self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        self.size = 0;
    }
}

struct FileLog(Mutex<Sink>);

static LOGGER: OnceLock<FileLog> = OnceLock::new();

/// "alpha_pos::controller::printing" → "printing", "alpha_pos_api::live" →
/// "api::live", "ureq::unversioned" → "ureq".
fn short(target: &str) -> &str {
    if let Some(rest) = target.strip_prefix("alpha_pos::") {
        return rest.strip_prefix("controller::").unwrap_or(rest);
    }
    if let Some(rest) = target.strip_prefix("alpha_pos_") {
        return rest;
    }
    target.split("::").next().unwrap_or(target)
}

fn ours(target: &str) -> bool {
    target == "alpha_pos" || target.starts_with("alpha_pos")
}

impl log::Log for FileLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= if ours(m.target()) { log::Level::Info } else { log::Level::Warn }
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = format!("{:<5} {}: {}", record.level(), short(record.target()), record.args());
        if let Ok(mut sink) = self.0.lock() {
            sink.write(&message);
        }
    }

    fn flush(&self) {
        if let Ok(mut sink) = self.0.lock() {
            sink.flush_repeats();
            if let Some(f) = sink.file.as_mut() {
                let _ = f.flush();
            }
        }
    }
}

/// Starts the log and the crash hook. Call once, first thing.
pub fn init() {
    let logger = LOGGER.get_or_init(|| FileLog(Mutex::new(Sink::open(path()))));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        log::error!("crash in the {} thread: {info}", thread.name().unwrap_or("unnamed"));
        log::logger().flush();
        default(info);
    }));
}

/// Writes out a pending "(repeated N times)" line: on a clean exit.
pub fn flush() {
    log::logger().flush();
}

/// The last `n` warnings and errors in the log, oldest first, for the
/// Status page. Reads only the file's end.
pub fn recent_problems(n: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    log::logger().flush();
    let Ok(mut f) = File::open(path()) else {
        return Vec::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)));
    let mut tail = Vec::new();
    let _ = f.read_to_end(&mut tail);
    let text = String::from_utf8_lossy(&tail);
    problems(&text, n)
}

fn problems(text: &str, n: usize) -> Vec<String> {
    let found: Vec<&str> = text.lines().filter(|l| l.get(20..26).is_some_and(|level| level == "WARN  " || level == "ERROR ")).collect();
    found[found.len().saturating_sub(n)..].iter().map(|l| l.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_read_short() {
        assert_eq!(short("alpha_pos::controller::printing"), "printing");
        assert_eq!(short("alpha_pos::main"), "main");
        assert_eq!(short("alpha_pos_api::live"), "api::live");
        assert_eq!(short("alpha_pos_link::server"), "link::server");
        assert_eq!(short("ureq::unversioned::transport"), "ureq");
        assert!(ours("alpha_pos_link::server") && ours("alpha_pos") && !ours("winit::platform"));
    }

    #[test]
    fn problems_are_the_last_warnings_and_errors() {
        let text = "2026-11-12 08:00:00 INFO  login: signed in\n\
                    2026-11-12 08:01:00 WARN  api: GET /orders: cannot reach the till\n\
                    2026-11-12 08:02:00 ERROR main: crash in the main thread\n\
                    2026-11-12 08:03:00 WARN  printing: printer Kassa: offline\n\
                    2026-11-12 08:04:00 (repeated 3 times)\n";
        let p = problems(text, 2);
        assert_eq!(p.len(), 2);
        assert!(p[0].contains("crash") && p[1].contains("offline"));
        assert_eq!(problems(text, 10).len(), 3);
    }

    #[test]
    fn repeats_fold_and_the_file_rotates() {
        let dir = std::env::temp_dir().join(format!("alpha-pos-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("alpha-pos.log");
        let mut sink = Sink::open(path.clone());
        for _ in 0..5 {
            sink.write("WARN  api: GET /orders: cannot reach the till");
        }
        sink.write("INFO  login: signed in");
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.lines().nth(1).unwrap().ends_with("(repeated 4 times)"));

        // Past the limit, the file moves aside and a fresh one starts.
        let long = "x".repeat(4096);
        for i in 0..300 {
            sink.write(&format!("{i} {long}"));
        }
        let old = path.with_extension("old.log");
        assert!(old.exists());
        assert!(fs::metadata(&path).unwrap().len() <= LIMIT);
        assert!(fs::metadata(&old).unwrap().len() <= LIMIT);
        let _ = fs::remove_dir_all(&dir);
    }
}
