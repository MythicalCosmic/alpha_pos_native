//! What the installer does, with or without a window.
//!
//! Install: unpack the app next to the old exe and swap it in by renaming
//! (the old one is kept until the new one is in place), copy this setup as
//! the uninstaller, add the Start-menu and desktop shortcuts, register the
//! "Installed apps" entry. Uninstall undoes all of that and never touches the
//! settings in %APPDATA%\AlphaPOS-Kassa.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

pub fn run(job: Job, close_app: bool, report: Report) -> Result<Outcome, String> {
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
        Job::Install => install(&paths, report)?,
        Job::Uninstall => uninstall(&paths, report)?,
    };
    for w in &warnings {
        log(&format!("warning: {w}"));
    }
    Ok(Outcome::Done(warnings))
}

/// `/S`: no window, closes a running Alpha POS without asking.
pub fn run_silent(job: Job) -> i32 {
    let report = |_: f32, step: &str| log(step);
    match run(job, true, &report) {
        Ok(_) => 0,
        Err(e) => {
            log(&format!("failed: {e}"));
            1
        }
    }
}

fn install(p: &Paths, report: Report) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    report(0.05, "Preparing…");
    fs::create_dir_all(&p.dir).map_err(|e| format!("Could not create the install folder: {e}"))?;
    remove_leftovers(&p.dir);

    report(0.15, "Unpacking…");
    let app = payload::unpack()?;
    report(0.45, "Copying files…");
    replace_file(&p.app(), &app)?;
    let me = std::env::current_exe().map_err(|e| format!("Could not find this installer: {e}"))?;
    if !same_file(&me, &p.uninstaller()) {
        let setup = fs::read(&me).map_err(|e| format!("Could not read this installer: {e}"))?;
        replace_file(&p.uninstaller(), &setup)?;
    }

    report(0.75, "Creating shortcuts…");
    for (what, lnk) in [("Start menu", &p.start_menu), ("desktop", &p.desktop)] {
        if let Err(e) = sys::create_shortcut(lnk, &p.app(), &p.dir, DISPLAY_NAME) {
            warnings.push(format!("The {what} shortcut could not be created ({e})."));
        }
    }
    remove_legacy_shortcuts(p);

    report(0.9, "Registering…");
    let size = |f: &Path| fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    let size_kb = ((size(&p.app()) + size(&p.uninstaller())) / 1024) as u32;
    sys::register(&p.dir, &p.app(), &p.uninstaller(), VERSION, size_kb)?;

    report(1.0, "Done");
    log(&format!("installed Alpha POS {VERSION} to {}", p.dir.display()));
    Ok(warnings)
}

fn uninstall(p: &Paths, report: Report) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    // The app first: if it cannot go, nothing else has changed yet.
    report(0.1, "Removing files…");
    remove_file(&p.app())?;

    report(0.35, "Removing shortcuts…");
    for lnk in [&p.start_menu, &p.desktop] {
        if let Err(e) = remove_file(lnk) {
            warnings.push(e);
        }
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
