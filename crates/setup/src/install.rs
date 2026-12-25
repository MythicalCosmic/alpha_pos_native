//! What the installer does, with or without a window.
//!
//! Install: unpack the app next to the old exe and swap it in by renaming
//! (the old one is kept until the new one is in place), copy this setup as
//! the uninstaller, add the Start-menu and desktop shortcuts, register the
//! "Installed apps" entry. Uninstall undoes all of that and never touches the
//! settings in %APPDATA%\AlphaPOS-Kassa.
//!
//! A branded installer (an overlay, BRAND_PACK.md §3) also: installs the
//! till server first on a main till (its Inno installer, silently), puts the
//! brand pack in the till's brand folder, names the shortcut and the
//! Installed-apps entry after the brand with its icon, leaves the role and an
//! install code for the till's first-run wizard, and removes the server's
//! own old «Alpha POS» desktop shortcut (one shortcut: the till).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::overlay::Overlay;
use crate::{VERSION, payload, sys};

pub const APP_NAME: &str = "Alpha POS";
/// What the cashier sees on shortcuts and in Installed apps. The desktop
/// server app (alpha_pos_local) is also called "Alpha POS" and puts its own
/// "Alpha POS" shortcut on the same desktop: the till's must not replace it.
///
/// A cafe's own build names its till after the cafe (crates/setup/build.rs).
pub const DISPLAY_NAME: &str = match env!("ALPHA_POS_KIT").as_bytes() {
    b"shehir" => "Şehir Cafe Kassa",
    b"sultan" => "Sultan Tandir Kassa",
    _ => "Alpha POS Kassa",
};
pub const APP_EXE: &str = "alpha-pos.exe";
pub const UNINSTALL_EXE: &str = "uninstall.exe";

/// How long a running Alpha POS gets to close by itself before it is ended.
const CLOSE_GRACE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Install,
    Uninstall,
}

impl Job {
    pub fn name(self) -> &'static str {
        match self {
            Job::Install => "install",
            Job::Uninstall => "uninstall",
        }
    }
}

pub enum Outcome {
    /// Finished; the strings are non-fatal problems worth showing.
    Done(Vec<String>),
    /// Alpha POS is open and `close_app` was false: ask first.
    AppRunning,
}

/// Why a run stopped; `engine`: the till server's installer failed (the
/// till alone can still be installed).
#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub engine: bool,
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure { message, engine: false }
    }
}

/// What this run installs beyond the till itself.
#[derive(Default)]
pub struct Options<'a> {
    pub overlay: Option<&'a Overlay>,
    /// "main" (the till server too, when the overlay carries it),
    /// "terminal", or "" (the till only, as the universal setup does).
    pub role: String,
    /// After the server's installer failed: the till only.
    pub skip_engine: bool,
}

/// The names the last install used (its setup.json, in the install folder),
/// so an upgrade by the universal setup keeps a cafe's shortcut name and
/// icon, and the uninstaller removes what was made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Installed {
    pub shortcut_name: String,
    pub display_name: String,
    pub icon: String,
}

impl Installed {
    pub fn read(dir: &Path) -> Installed {
        let Ok(text) = fs::read_to_string(dir.join(SETUP_JSON)) else { return Installed::default() };
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let s = |k: &str| v.get(k).and_then(serde_json::Value::as_str).unwrap_or("").trim().to_string();
        Installed { shortcut_name: alpha_pos_pack::brand::file_name(&s("shortcut_name")), display_name: s("display_name"), icon: s("icon") }
    }

    fn write(&self, dir: &Path) -> std::io::Result<()> {
        let json = serde_json::json!({"shortcut_name": self.shortcut_name, "display_name": self.display_name, "icon": self.icon});
        fs::write(dir.join(SETUP_JSON), serde_json::to_string_pretty(&json).unwrap_or_default())
    }
}

const SETUP_JSON: &str = "setup.json";
const BRAND_ICON: &str = "brand.ico";

/// Where everything goes, for the current Windows user.
pub struct Paths {
    /// %LOCALAPPDATA%\Programs\Alpha POS
    pub dir: PathBuf,
    /// ...\Start Menu\Programs\Alpha POS Kassa.lnk
    pub start_menu: PathBuf,
    /// ...\Desktop\Alpha POS Kassa.lnk
    pub desktop: PathBuf,
    /// The "Alpha POS.lnk" shortcuts 0.1.0 and 0.1.1 made. That name is the
    /// desktop server app's too, so one is removed only while it opens this
    /// till.
    pub legacy: Vec<PathBuf>,
    /// ...\Start Menu\Programs and ...\Desktop (a brand names its shortcut).
    pub programs: PathBuf,
    pub desktop_dir: PathBuf,
    /// The till server: %LOCALAPPDATA%\Programs\AlphaPOS\AlphaPOS.exe and
    /// its data, %LOCALAPPDATA%\AlphaPOS (never touched here).
    pub engine_exe: PathBuf,
    pub engine_data: PathBuf,
    /// %APPDATA%\AlphaPOS-Kassa: the till's settings and brand folder.
    pub till_settings: PathBuf,
}

impl Paths {
    pub fn app(&self) -> PathBuf {
        self.dir.join(APP_EXE)
    }
    pub fn uninstaller(&self) -> PathBuf {
        self.dir.join(UNINSTALL_EXE)
    }
}

/// Progress for the window (fraction 0..1, what is happening now).
pub type Report<'a> = &'a dyn Fn(f32, &str);

pub fn run(job: Job, close_app: bool, report: Report, opts: &Options) -> Result<Outcome, Failure> {
    let paths = sys::paths()?;
    let running = sys::running_instances(&paths.app());
    if !running.is_empty() {
        if !close_app {
            return Ok(Outcome::AppRunning);
        }
        report(0.02, "Closing Alpha POS…");
        log(&format!("closing Alpha POS (pid {running:?})"));
        sys::close_instances(&running, CLOSE_GRACE)?;
    }
    let warnings = match job {
        Job::Install => install(&paths, report, opts)?,
        Job::Uninstall => uninstall(&paths, report)?,
    };
    for w in &warnings {
        log(&format!("warning: {w}"));
    }
    Ok(Outcome::Done(warnings))
}

/// `/S`: no window, closes a running Alpha POS without asking.
pub fn run_silent(job: Job, opts: &Options) -> i32 {
    let report = |_: f32, step: &str| log(step);
    match run(job, true, &report, opts) {
        Ok(_) => 0,
        Err(e) => {
            log(&format!("failed: {}", e.message));
            1
        }
    }
}

/// The names this install uses: a brand's, else the last install's, else
/// the kit's (crates/setup/build.rs).
fn names(p: &Paths, opts: &Options) -> Installed {
    if let Some(info) = opts.overlay.and_then(|o| o.brand.as_ref()).map(|b| &b.info) {
        let icon = if opts.overlay.and_then(|o| o.brand.as_ref()).is_some_and(|b| b.file("app.ico").is_some()) { BRAND_ICON } else { "" };
        return Installed { shortcut_name: info.shortcut_name.clone(), display_name: info.product_name.clone(), icon: icon.into() };
    }
    let before = Installed::read(&p.dir);
    if !before.shortcut_name.is_empty() {
        return before;
    }
    Installed { shortcut_name: DISPLAY_NAME.into(), display_name: DISPLAY_NAME.into(), icon: String::new() }
}

fn install(p: &Paths, report: Report, opts: &Options) -> Result<Vec<String>, Failure> {
    let mut warnings = Vec::new();
    // A main till's server goes in first: the till then starts it.
    let engine = opts.overlay.filter(|o| o.engine.is_some() && opts.role == "main" && !opts.skip_engine);
    let (base, span) = if engine.is_some() { (0.62, 0.38) } else { (0.0, 1.0) };
    let at = |f: f32| base + span * f;
    if let Some(o) = engine {
        install_engine(o, p, report)?;
    }
    report(at(0.05), "Preparing…");
    fs::create_dir_all(&p.dir).map_err(|e| format!("Could not create the install folder: {e}"))?;
    remove_leftovers(&p.dir);

    report(at(0.15), "Unpacking…");
    let app = payload::unpack()?;
    report(at(0.45), "Copying files…");
    replace_file(&p.app(), &app)?;
    let me = std::env::current_exe().map_err(|e| format!("Could not find this installer: {e}"))?;
    if !same_file(&me, &p.uninstaller()) {
        replace_file(&p.uninstaller(), &uninstaller_bytes(&me, opts.overlay)?)?;
    }

    // The brand: its pack for the till, its icon for the shortcuts.
    let names = names(p, opts);
    if let Some(pack) = opts.overlay.and_then(|o| o.brand.as_ref()) {
        report(at(0.6), "Putting on the restaurant's look…");
        match alpha_pos_pack::brand::install(pack, &p.till_settings.join("brand")) {
            Ok(()) => log(&format!("brand pack {} v{} put in {}", pack.info.id, pack.info.version, p.till_settings.join("brand").display())),
            Err(e) => warnings.push(format!("The restaurant's look could not be put on ({e}).")),
        }
        if let Some(ico) = pack.file("app.ico")
            && let Err(e) = fs::write(p.dir.join(BRAND_ICON), ico)
        {
            log(&format!("could not write the brand icon: {e}"));
        }
    }
    if let Some(o) = opts.overlay {
        leave_presets(p, o, &opts.role);
    }

    report(at(0.75), "Creating shortcuts…");
    let icon = (!names.icon.is_empty()).then(|| p.dir.join(&names.icon)).filter(|i| i.is_file());
    let lnk = format!("{}.lnk", names.shortcut_name);
    let (start_menu, desktop) = (p.programs.join(&lnk), p.desktop_dir.join(&lnk));
    for (what, lnk) in [("Start menu", &start_menu), ("desktop", &desktop)] {
        if let Err(e) = sys::create_shortcut(lnk, &p.app(), &p.dir, &names.display_name, icon.as_deref()) {
            warnings.push(format!("The {what} shortcut could not be created ({e})."));
        }
    }
    // One shortcut per place: an earlier name of this till goes.
    let before = Installed::read(&p.dir);
    for old in [before.shortcut_name.as_str(), DISPLAY_NAME] {
        if !old.is_empty() && old != names.shortcut_name {
            let lnk = format!("{old}.lnk");
            remove_shortcuts_to(&[p.programs.join(&lnk), p.desktop_dir.join(&lnk)], &p.app());
        }
    }
    remove_legacy_shortcuts(p);
    // The till server's own old desktop shortcut: the till is the one app now.
    if opts.role == "main" || engine.is_some() {
        remove_shortcuts_to(&[p.desktop_dir.join("Alpha POS.lnk")], &p.engine_exe);
    }
    if let Err(e) = names.write(&p.dir) {
        log(&format!("could not write {SETUP_JSON}: {e}"));
    }

    report(at(0.9), "Registering…");
    let size = |f: &Path| fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    let size_kb = ((size(&p.app()) + size(&p.uninstaller())) / 1024) as u32;
    sys::register(&p.dir, &p.app(), &p.uninstaller(), VERSION, size_kb, &names.display_name, icon.as_deref())?;

    report(1.0, "Done");
    log(&format!("installed Alpha POS {VERSION} to {} as {:?}", p.dir.display(), names.display_name));
    Ok(warnings)
}

/// The uninstaller is this setup without its overlay (the server installer
/// in it is big), with the brand kept so it shows the same look.
fn uninstaller_bytes(me: &Path, overlay: Option<&Overlay>) -> Result<Vec<u8>, String> {
    let mut bytes = fs::read(me).map_err(|e| format!("Could not read this installer: {e}"))?;
    let Some(o) = overlay else { return Ok(bytes) };
    bytes.truncate(o.exe_len as usize);
    if let Some(pack) = &o.brand {
        let mut zip = alpha_pos_pack::zip::Writer::default();
        for (name, data) in &pack.files {
            zip.add(&format!("brand/{name}"), data, !name.ends_with(".png"));
        }
        let zip = zip.finish();
        let offset = bytes.len() as u64;
        bytes.extend_from_slice(&zip);
        bytes.extend_from_slice(&alpha_pos_pack::overlay::footer(offset, zip.len() as u64));
    }
    Ok(bytes)
}

/// The role and an install code for the till's first-run wizard, on a till
/// that was never set up here (an upgrade keeps its own settings).
fn leave_presets(p: &Paths, o: &Overlay, role: &str) {
    if p.till_settings.join("settings.json").exists() {
        return;
    }
    let p_role = if role.is_empty() { o.presets.role.as_str() } else { role };
    if p_role.is_empty() && o.presets.install_code.is_empty() && o.presets.server_url.is_empty() {
        return;
    }
    let _ = fs::create_dir_all(&p.till_settings);
    match fs::write(p.till_settings.join("install.json"), o.presets.to_json(role)) {
        Ok(()) => log(&format!("left the presets for the till (role {p_role:?}, code {})", !o.presets.install_code.is_empty())),
        Err(e) => log(&format!("could not leave the presets for the till: {e}")),
    }
}

/// What Inno's exit codes mean (its documentation, «Setup Exit Codes»).
pub fn inno_exit(code: i32) -> &'static str {
    match code {
        1 => "it failed to start",
        2 => "it was cancelled before it began",
        3 => "a fatal error while it prepared",
        4 => "a fatal error while it installed",
        5 => "it was cancelled while it installed",
        6 => "it was ended by force",
        7 => "it found it cannot go on (a file in use, or no permission)",
        8 => "it found it cannot go on until Windows restarts",
        _ => "an unknown error",
    }
}

/// The till server's installer, silently: out of the overlay into %TEMP%,
/// a running server asked to stop first, then Inno with ONE_APP.md's flags.
fn install_engine(o: &Overlay, p: &Paths, report: Report) -> Result<(), Failure> {
    let fail = |message: String| Failure { message, engine: true };
    report(0.02, "Unpacking the till server…");
    let temp = std::env::temp_dir();
    let exe = temp.join(format!("AlphaPOS-Server-Setup-{}.exe", std::process::id()));
    let inno_log = temp.join("AlphaPOS-Server-Setup.log");
    o.extract_engine(&exe, &mut |n, total| {
        if total > 0 && n % (4 << 20) < 65_536 {
            report(0.02 + 0.10 * n as f32 / total as f32, "Unpacking the till server…");
        }
    })
    .map_err(fail)?;
    stop_engine(p, report);
    report(0.15, "Installing the till server…");
    log(&format!("running the till server's installer {} (log {})", exe.display(), inno_log.display()));
    let code = sys::run_engine_installer(&exe, &inno_log, &mut |ran| {
        // Inno says nothing while it works silently: a bar that keeps moving,
        // slower and slower, and the time it has taken.
        let t = ran.as_secs_f32();
        let f = 0.15 + 0.45 * (1.0 - (-t / 80.0).exp());
        report(f, &format!("Installing the till server… {}:{:02}", ran.as_secs() / 60, ran.as_secs() % 60));
    });
    let _ = fs::remove_file(&exe);
    let code = code.map_err(fail)?;
    if code != 0 {
        let tail = tail_lines(&inno_log, 4);
        log(&format!("the till server's installer ended with code {code}: {}", inno_exit(code)));
        return Err(fail(format!(
            "The till server could not be installed: {} (code {code}).{}\nDetails: {}",
            inno_exit(code),
            if tail.is_empty() { String::new() } else { format!("\n{tail}") },
            inno_log.display()
        )));
    }
    if !p.engine_exe.is_file() {
        return Err(fail(format!("The till server's installer finished, but {} is not there. Details: {}", p.engine_exe.display(), inno_log.display())));
    }
    log(&format!("the till server is installed: {}", p.engine_exe.display()));
    report(0.61, "The till server is installed");
    Ok(())
}

/// A running till server is asked to stop before its files are replaced
/// (its database closes cleanly); its installer copes with one that does
/// not answer.
fn stop_engine(p: &Paths, report: Report) {
    let Ok(text) = fs::read_to_string(p.engine_data.join("engine.json")) else { return };
    let state: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let pid = state.get("pid").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;
    if pid == 0 || !sys::process_alive(pid) {
        return;
    }
    let port = state.get("control_port").and_then(serde_json::Value::as_u64).unwrap_or(8780) as u16;
    let token = fs::read_to_string(p.engine_data.join(".control_token")).unwrap_or_default();
    report(0.13, "Stopping the till server…");
    match control_post(port, token.trim(), "engine_shutdown", r#"["updated by the till's setup"]"#) {
        Ok(()) => log(&format!("asked the till server (pid {pid}) to stop")),
        Err(e) => {
            log(&format!("the till server (pid {pid}) could not be asked to stop ({e}); its installer closes it"));
            return;
        }
    }
    let until = std::time::Instant::now() + Duration::from_secs(90);
    while sys::process_alive(pid) && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(500));
    }
    if sys::process_alive(pid) {
        log(&format!("the till server (pid {pid}) is still running after 90 s; its installer closes it"));
    }
}

/// One POST to the till server's control API, over a plain socket (loopback).
fn control_post(port: u16, token: &str, method: &str, body: &str) -> Result<(), String> {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    write!(
        s,
        "POST /api/{method} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Control-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(|e| e.to_string())?;
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    if answer.starts_with("HTTP/1.1 200") || answer.starts_with("HTTP/1.0 200") { Ok(()) } else { Err(answer.lines().next().unwrap_or("no answer").to_string()) }
}

fn tail_lines(path: &Path, n: usize) -> String {
    let text = fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Removes those shortcuts that open `target` (and only those).
fn remove_shortcuts_to(lnks: &[PathBuf], target: &Path) {
    for lnk in lnks {
        if !lnk.exists() {
            continue;
        }
        match sys::shortcut_target(lnk) {
            Some(t) if same_file(&t, target) => match remove_file(lnk) {
                Ok(()) => log(&format!("removed the shortcut {}", lnk.display())),
                Err(e) => log(&e),
            },
            Some(t) => log(&format!("kept {}: it opens {}", lnk.display(), t.display())),
            None => log(&format!("kept {}: its target could not be read", lnk.display())),
        }
    }
}

fn uninstall(p: &Paths, report: Report) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    let names = Installed::read(&p.dir);
    // The app first: if it cannot go, nothing else has changed yet.
    report(0.1, "Removing files…");
    remove_file(&p.app())?;

    report(0.35, "Removing shortcuts…");
    for lnk in [&p.start_menu, &p.desktop] {
        if let Err(e) = remove_file(lnk) {
            warnings.push(e);
        }
    }
    // A brand's shortcut names (setup.json).
    if !names.shortcut_name.is_empty() && names.shortcut_name != DISPLAY_NAME {
        let lnk = format!("{}.lnk", names.shortcut_name);
        for path in [p.programs.join(&lnk), p.desktop_dir.join(&lnk)] {
            if let Err(e) = remove_file(&path) {
                warnings.push(e);
            }
        }
    }
    for extra in [SETUP_JSON, BRAND_ICON] {
        let _ = fs::remove_file(p.dir.join(extra));
    }
    remove_legacy_shortcuts(p);

    report(0.55, "Removing registration…");
    sys::unregister()?;

    report(0.75, "Cleaning up…");
    // A running uninstaller cannot delete itself: move it out of the folder
    // first; it is deleted once it exits.
    if let Ok(me) = std::env::current_exe() {
        if is_inside(&me, &p.dir) {
            if let Err(e) = sys::self_delete_outside(&p.dir) {
                log(&format!("could not schedule the uninstaller's removal: {e}"));
            }
        }
    }
    if let Err(e) = remove_file(&p.uninstaller()) {
        warnings.push(e);
    }
    remove_leftovers(&p.dir);
    match fs::remove_dir(&p.dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // Only ever removed when empty: files someone put there stay.
        Err(e) => log(&format!("kept {}: {e}", p.dir.display())),
    }

    report(1.0, "Done");
    log("removed Alpha POS (settings kept)");
    Ok(warnings)
}

/// Writes `bytes` to `dest` without ever leaving it half-written: the new
/// file is written and flushed beside it, the old one renamed away (that
/// works even while it runs), the new one renamed into place.
fn replace_file(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let new = with_suffix(dest, ".new");
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&new)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&new);
        return Err(format!("Could not write {}: {e}", name(&new)));
    }
    if dest.exists() {
        let old = with_suffix(dest, &format!(".{}.old", std::process::id()));
        if let Err(e) = fs::rename(dest, &old) {
            let _ = fs::remove_file(&new);
            return Err(format!("Could not replace {}: {e}", name(dest)));
        }
        if let Err(e) = fs::rename(&new, dest) {
            let _ = fs::rename(&old, dest);
            return Err(format!("Could not replace {}: {e}", name(dest)));
        }
        // Fails while an old copy still runs; the next install cleans it up.
        let _ = fs::remove_file(&old);
    } else {
        fs::rename(&new, dest).map_err(|e| format!("Could not write {}: {e}", name(dest)))?;
    }
    Ok(())
}

/// Deletes a file that may be gone already; retries briefly, since a
/// process that has just been closed can hold it for a moment.
fn remove_file(path: &Path) -> Result<(), String> {
    for attempt in 0.. {
        match fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if attempt >= 20 => return Err(format!("Could not remove {}: {e}", name(path))),
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    unreachable!()
}

/// Removes the old "Alpha POS.lnk" shortcuts that open this till. One that
/// opens anything else (the desktop server app) is left alone.
fn remove_legacy_shortcuts(p: &Paths) {
    for lnk in &p.legacy {
        if !lnk.exists() {
            continue;
        }
        match sys::shortcut_target(lnk) {
            Some(target) if same_file(&target, &p.app()) => match remove_file(lnk) {
                Ok(()) => log(&format!("removed the old shortcut {}", lnk.display())),
                Err(e) => log(&e),
            },
            Some(target) => log(&format!("kept {}: it opens {}", lnk.display(), target.display())),
            None => log(&format!("kept {}: its target could not be read", lnk.display())),
        }
    }
}

/// *.new and *.old files that an interrupted or overlapping run left behind.
fn remove_leftovers(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.ends_with(".new") || name.ends_with(".old") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// File name for messages; full paths wrap badly in the window and the
/// folder is shown there anyway.
fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn normalized(path: &Path) -> String {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.to_string_lossy().to_lowercase()
}

fn same_file(a: &Path, b: &Path) -> bool {
    normalized(a) == normalized(b)
}

fn is_inside(file: &Path, dir: &Path) -> bool {
    let (file, dir) = (normalized(file), normalized(dir));
    file.strip_prefix(&dir).is_some_and(|rest| rest.starts_with(['\\', '/']))
}

/// Appends a line to %TEMP%\AlphaPOS-Setup.log (best effort).
pub fn log(line: &str) {
    let path = log_path();
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} [{}] {line}", sys::timestamp(), std::process::id());
    }
}

pub fn log_path() -> PathBuf {
    std::env::temp_dir().join("AlphaPOS-Setup.log")
}
