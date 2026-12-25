//! The till server ("engine") on this PC, for a main till: where it is
//! installed, whether it runs (its state file `engine.json`), starting it
//! headless, its control API's port and token, and its log files.
//!
//!   Windows: %LOCALAPPDATA%\Programs\AlphaPOS\AlphaPOS.exe
//!            %LOCALAPPDATA%\AlphaPOS\{engine.json, .control_token, logs\}
//!   Linux:   $XDG_DATA_HOME/AlphaPOS (development, tools/fake-engine.py)
//!
//! `ALPHA_POS_ENGINE_DATA` and `ALPHA_POS_ENGINE_EXE` point elsewhere
//! (development, `--drive-server`).

use std::path::{Path, PathBuf};

use alpha_pos_api::control::Control;
use serde::Deserialize;

/// The control API's usual port (the server picks another when it is taken
/// and says so in engine.json).
pub const CONTROL_PORT: u16 = 8780;
pub const POS_PORT: u16 = 8000;

/// engine.json, as the server rewrites it on every phase change.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct State {
    pub schema: i64,
    pub pid: u32,
    pub version: String,
    pub headless: bool,
    pub control_port: u16,
    pub pos_port: u16,
    pub started_at: String,
    /// "starting_database", "migrating", "starting_server", "ready", "failed", "stopping"
    pub phase: String,
    pub message: String,
    pub updated_at: String,
    /// "headless" or "panel" (the old window).
    pub mode: String,
    /// A restart or a self-update hands the file on: `pid` is then the next
    /// engine's (restarting) or the update helper's (updating), phase
    /// "stopping". Running, not stopped: no second engine may start.
    pub restarting: bool,
    pub updating: bool,
    pub update_version: String,
}

impl State {
    pub fn control_port(&self) -> u16 {
        if self.control_port == 0 { CONTROL_PORT } else { self.control_port }
    }
    pub fn pos_port(&self) -> u16 {
        if self.pos_port == 0 { POS_PORT } else { self.pos_port }
    }
}

/// What this PC's till server is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    /// No AlphaPOS.exe and no state file: this PC has no till server.
    Absent,
    /// Installed (or once ran here) and not running now.
    Stopped,
    Running(State),
}

/// %LOCALAPPDATA%, also when the variable is missing (a start from the
/// Startup folder may lack it; the server derives it the same way).
#[cfg(windows)]
fn local_app_data() -> PathBuf {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Users\Default"));
    home.join("AppData").join("Local")
}

/// Where the server keeps its data, state file and token.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ALPHA_POS_ENGINE_DATA").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        local_app_data().join("AlphaPOS")
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".local").join("share"));
        base.join("AlphaPOS")
    }
}

/// The server program.
pub fn exe() -> PathBuf {
    if let Some(exe) = std::env::var_os("ALPHA_POS_ENGINE_EXE").filter(|d| !d.is_empty()) {
        return PathBuf::from(exe);
    }
    #[cfg(windows)]
    {
        local_app_data().join("Programs").join("AlphaPOS").join("AlphaPOS.exe")
    }
    #[cfg(not(windows))]
    {
        data_dir().join("AlphaPOS")
    }
}

pub fn installed() -> bool {
    exe().is_file()
}

pub fn state_path() -> PathBuf {
    data_dir().join("engine.json")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// The state file as written, alive or not.
pub fn read_state() -> Option<State> {
    let bytes = std::fs::read(state_path()).ok()?;
    parse_state(&bytes)
}

pub fn parse_state(bytes: &[u8]) -> Option<State> {
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str::<State>(text.trim_start_matches('\u{feff}')).ok().filter(|s| s.schema >= 1 && s.pid > 0)
}

/// Is the server running? A state file whose process is gone is stale.
pub fn seen() -> Seen {
    match read_state() {
        // During a self-update the pid is the update helper's (not AlphaPOS.exe).
        Some(state) if (state.updating && alive(state.pid)) || is_engine(state.pid) => Seen::Running(state),
        Some(_) => Seen::Stopped,
        None if installed() => Seen::Stopped,
        None => Seen::Absent,
    }
}

/// The control API's token: one line, written by the server for this
/// Windows user only.
pub fn token() -> Option<String> {
    let text = std::fs::read_to_string(data_dir().join(".control_token")).ok()?;
    let token = text.trim().to_string();
    (!token.is_empty()).then_some(token)
}

/// The control API of the server running here (its port from engine.json,
/// or the usual one for a server too old to write it).
pub fn control() -> Option<Control> {
    let port = read_state().map_or(CONTROL_PORT, |s| s.control_port());
    Some(Control::new(port, &token()?))
}

/// Starts the server headless: no window, no console, detached, so it keeps
/// running when the till closes. Returns its process id.
pub fn start_headless() -> Result<u32, String> {
    let exe = exe();
    if !exe.is_file() {
        return Err(format!("{} is not installed", exe.display()));
    }
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--headless")
        .current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // The till's own drawing choice means nothing to the server.
        .env_remove("SLINT_BACKEND");
    let child = spawn_detached(&mut cmd).map_err(|e| format!("{}: {e}", exe.display()))?;
    let pid = child.id();
    log::info!("started the till server: {} --headless (pid {pid})", exe.display());
    // Reap it if it ends while the till runs (no zombie on Linux).
    std::thread::Builder::new().name("engine-reaper".into()).spawn(move || {
        let mut child = child;
        let _ = child.wait();
    }).ok();
    Ok(pid)
}

#[cfg(windows)]
fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Out of the till's job (a launcher that kills its children on close
    // must not take the server down); a job that forbids it: stay in it.
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
    match cmd.spawn() {
        Ok(child) => Ok(child),
        Err(_) => {
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
            cmd.spawn()
        }
    }
}

#[cfg(not(windows))]
fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    // Its own process group: a Ctrl+C in the till's terminal is not its.
    cmd.process_group(0);
    cmd.spawn()
}

/// Whether process `pid` runs.
#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    process_info(pid).is_some()
}

/// Whether process `pid` runs and is the till server: process ids come
/// back, and a stale engine.json must not point at someone else's program.
#[cfg(windows)]
fn is_engine(pid: u32) -> bool {
    match process_info(pid) {
        None => false,
        // Cannot tell: trust the state file.
        Some(None) => true,
        Some(Some(image)) => {
            let want = exe().file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let got = Path::new(&image).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            // A script started through an interpreter (development) runs as that interpreter.
            got == want || got == "alphapos.exe" || got.starts_with("python")
        }
    }
}

/// None: not running; Some(path of its program, when Windows says).
#[cfg(windows)]
fn process_info(pid: u32) -> Option<Option<String>> {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};

    // SAFETY: plain Win32 calls on a handle checked for null and closed
    // once; the buffer outlives the call that fills it.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut code = 0u32;
        let running = GetExitCodeProcess(process, &mut code) != 0 && code == STILL_ACTIVE as u32;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        running.then(|| named.then(|| String::from_utf16_lossy(&buf[..len as usize])))
    }
}

#[cfg(not(windows))]
fn is_engine(pid: u32) -> bool {
    alive(pid)
}

#[cfg(not(windows))]
pub fn alive(pid: u32) -> bool {
    // A zombie (ended, not yet reaped) is not running.
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next()).is_some_and(|state| state != "Z" && state != "X"),
        Err(_) => false,
    }
}

/// The last `lines` lines of the server's own log files, newest last: what
/// «Details» shows when the control API cannot be asked (the server did not
/// get that far).
pub fn log_tail(lines: usize) -> Vec<String> {
    for name in ["desktop_boot.log", "error.log", "app.log"] {
        let path = logs_dir().join(name);
        if let Some(tail) = tail_of(&path, lines)
            && !tail.is_empty()
        {
            return tail;
        }
    }
    Vec::new()
}

fn tail_of(path: &Path, lines: usize) -> Option<Vec<String>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.seek(SeekFrom::End(0)).ok()?;
    let start = len.saturating_sub(64 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut all: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect();
    if start > 0 && !all.is_empty() {
        all.remove(0); // cut in the middle
    }
    let skip = all.len().saturating_sub(lines);
    Some(all.split_off(skip))
}

/// The installer's presets for the first-run wizard (BRAND_PACK.md §3:
/// install.json, copied into the till's settings folder by the setup).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Presets {
    pub install_code: String,
    pub server_url: String,
    pub role: String,
}

pub fn presets_path() -> PathBuf {
    crate::config::dir().join("install.json")
}

pub fn presets() -> Option<Presets> {
    let bytes = std::fs::read(presets_path()).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// The presets were used: they never set up the till twice.
pub fn forget_presets() {
    let _ = std::fs::remove_file(presets_path());
}

/// The till's brand folder (BRAND_PACK.md §2), where an install code's pack goes.
pub fn brand_dir() -> PathBuf {
    crate::config::dir().join("brand")
}

/// Places a copy of the logs can go to: the desktop, then each USB drive.
pub fn export_places() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Some(desktop) = desktop_dir() {
        out.push((String::new(), desktop));
    }
    out.extend(usb_drives());
    out
}

#[cfg(windows)]
fn desktop_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned string is read up to its NUL and freed once.
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT as u32, std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
            return std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Desktop"));
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
        CoTaskMemFree(p as *const _);
        Some(PathBuf::from(path))
    }
}

#[cfg(not(windows))]
fn desktop_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let desktop = home.join("Desktop");
    Some(if desktop.is_dir() { desktop } else { home })
}

/// Removable drives ("E:\"), with their letter as the label.
#[cfg(windows)]
fn usb_drives() -> Vec<(String, PathBuf)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_REMOVABLE: u32 = 2;
    let mut out = Vec::new();
    // SAFETY: GetLogicalDrives takes nothing; each root string is NUL-terminated.
    let mask = unsafe { GetLogicalDrives() };
    for i in 2..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain(Some(0)).collect();
        if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOVABLE {
            out.push((format!("{letter}:"), PathBuf::from(format!("{letter}:\\"))));
        }
    }
    out
}

#[cfg(not(windows))]
fn usb_drives() -> Vec<(String, PathBuf)> {
    let user = std::env::var("USER").unwrap_or_default();
    let mut out = Vec::new();
    for base in [format!("/media/{user}"), format!("/run/media/{user}")] {
        if let Ok(entries) = std::fs::read_dir(&base) {
            for e in entries.flatten() {
                if e.path().is_dir() {
                    out.push((e.file_name().to_string_lossy().into_owned(), e.path()));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_file_is_read_as_the_server_writes_it() {
        let s = parse_state(
            br#"{"schema": 1, "pid": 1234, "version": "1.0.51", "headless": true, "control_port": 8781, "pos_port": 8000,
                "started_at": "2026-12-25T09:00:00+05:00", "phase": "migrating", "message": "Applying 3 migrations", "updated_at": "x",
                "future_key": 7}"#,
        )
        .unwrap();
        assert_eq!((s.pid, s.phase.as_str(), s.control_port(), s.pos_port()), (1234, "migrating", 8781, 8000));
        // The hand-off of a self-update (ONE_APP.md, as the server writes it).
        let update = parse_state(br#"{"schema": 1, "pid": 77, "phase": "stopping", "updating": true, "update_version": "1.0.52", "mode": "headless"}"#).unwrap();
        assert!(update.updating && !update.restarting && update.update_version == "1.0.52" && update.mode == "headless");
        // An older server leaves the ports out: the usual ones.
        let old = parse_state(br#"{"schema": 1, "pid": 9, "phase": "ready"}"#).unwrap();
        assert_eq!((old.control_port(), old.pos_port()), (CONTROL_PORT, POS_PORT));
        assert!(parse_state(b"{}").is_none(), "no pid: no state");
        assert!(parse_state(b"garbage").is_none());
        assert!(parse_state("\u{feff}{\"schema\":1,\"pid\":5}".as_bytes()).is_some());
    }

    #[test]
    fn this_process_is_alive_and_a_made_up_one_is_not() {
        assert!(alive(std::process::id()));
        assert!(!alive(u32::MAX - 7));
    }
}
