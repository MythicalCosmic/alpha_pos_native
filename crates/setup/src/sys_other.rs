//! Not Windows: enough for `cargo check` and `--snapshot` on a Linux dev box.
//! Installing is refused.

use std::path::Path;
use std::time::Duration;

use slint::winit_030::winit;

use crate::install::Paths;

const ONLY_WINDOWS: &str = "Alpha POS Setup only installs on Windows.";

pub fn paths() -> Result<Paths, String> {
    Err(ONLY_WINDOWS.into())
}

pub fn running_instances(_exe: &Path) -> Vec<u32> {
    Vec::new()
}

pub fn close_instances(_pids: &[u32], _grace: Duration) -> Result<(), String> {
    Ok(())
}

pub fn create_shortcut(_lnk: &Path, _target: &Path, _dir: &Path, _description: &str, _icon: Option<&Path>) -> Result<(), String> {
    Err(ONLY_WINDOWS.into())
}

pub fn shortcut_target(_lnk: &Path) -> Option<std::path::PathBuf> {
    None
}

pub fn register(_dir: &Path, _app: &Path, _uninstaller: &Path, _version: &str, _size_kb: u32, _name: &str, _icon: Option<&Path>) -> Result<(), String> {
    Err(ONLY_WINDOWS.into())
}

pub fn unregister() -> Result<(), String> {
    Err(ONLY_WINDOWS.into())
}

pub fn installed_version() -> Option<String> {
    None
}

pub fn launch(_exe: &Path, _dir: &Path) -> Result<(), String> {
    Err(ONLY_WINDOWS.into())
}

pub fn self_delete_outside(_dir: &Path) -> Result<(), String> {
    Err(ONLY_WINDOWS.into())
}

pub fn run_engine_installer(_exe: &Path, _log: &Path, _tick: &mut dyn FnMut(Duration)) -> Result<i32, String> {
    Err(ONLY_WINDOWS.into())
}

pub fn process_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

pub fn single_instance() -> bool {
    true
}

pub fn system_scale() -> f32 {
    1.0
}

pub fn timestamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("unix {secs}")
}

pub fn error_box(text: &str) {
    eprintln!("{text}");
}

pub fn window_attributes(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    attrs
}
