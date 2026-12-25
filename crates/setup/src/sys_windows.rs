//! The Windows side: known folders, shortcuts, the "Installed apps" entry,
//! finding and closing a running Alpha POS, the window icon and position.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use slint::winit_030::winit;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError, HANDLE, HWND, LPARAM, RECT, WAIT_OBJECT_0, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW,
    RegSetValueExW,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW,
    TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_RoamingAppData, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, MB_ICONERROR, MB_OK, MessageBoxW, PostMessageW, SPI_GETWORKAREA,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_CLOSE,
};
use windows::core::{BOOL, GUID, Interface, PCWSTR, PWSTR};

use crate::install::{self, Paths};

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\AlphaPOS";

/// A NUL-terminated UTF-16 string that lives as long as the PCWSTR handed out.
struct Wide(Vec<u16>);

impl Wide {
    fn new(s: impl AsRef<OsStr>) -> Wide {
        Wide(s.as_ref().encode_wide().chain(Some(0)).collect())
    }
    fn pcwstr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}

fn known_folder(id: &GUID) -> Result<PathBuf, String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| format!("Windows folder lookup failed: {e}"))?;
        let path = PathBuf::from(OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0 as _));
        Ok(path)
    }
}

pub fn paths() -> Result<Paths, String> {
    let (programs, desktop) = (known_folder(&FOLDERID_Programs)?, known_folder(&FOLDERID_Desktop)?);
    let lnk = format!("{}.lnk", install::DISPLAY_NAME);
    let local = known_folder(&FOLDERID_LocalAppData)?;
    let roaming = known_folder(&FOLDERID_RoamingAppData)?;
    Ok(Paths {
        dir: local.join("Programs").join(install::APP_NAME),
        start_menu: programs.join(&lnk),
        desktop: desktop.join(&lnk),
        legacy: vec![programs.join("Alpha POS.lnk"), desktop.join("Alpha POS.lnk")],
        programs,
        desktop_dir: desktop,
        engine_exe: local.join("Programs").join("AlphaPOS").join("AlphaPOS.exe"),
        engine_data: local.join("AlphaPOS"),
        till_settings: roaming.join("AlphaPOS-Kassa"),
    })
}

/// Process ids of every Alpha POS running from `exe`.
pub fn running_instances(exe: &Path) -> Vec<u32> {
    let want = exe.to_string_lossy().to_lowercase();
    let name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut pids = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return pids };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase() == name
                && process_path(entry.th32ProcessID).is_some_and(|p| p.to_lowercase() == want)
            {
                pids.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    pids
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Asks each instance to close (WM_CLOSE to its windows, as if the user had
/// clicked X), waits up to `grace`, then ends whatever is still running.
pub fn close_instances(pids: &[u32], grace: Duration) -> Result<(), String> {
    unsafe extern "system" fn ask_to_close(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let pids = unsafe { &*(lparam.0 as *const Vec<u32>) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pids.contains(&pid) && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        true.into()
    }

    let pids = pids.to_vec();
    let mut stuck = Vec::new();
    unsafe {
        let handles: Vec<(u32, HANDLE)> =
            pids.iter().filter_map(|&pid| OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid).ok().map(|h| (pid, h))).collect();
        let _ = EnumWindows(Some(ask_to_close), LPARAM(&pids as *const Vec<u32> as isize));
        let deadline = Instant::now() + grace;
        for (pid, process) in handles {
            let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
            if WaitForSingleObject(process, left) != WAIT_OBJECT_0 {
                install::log(&format!("Alpha POS (pid {pid}) did not close by itself, ending it"));
                if TerminateProcess(process, 1).is_err() || WaitForSingleObject(process, 5000) != WAIT_OBJECT_0 {
                    stuck.push(pid);
                }
            }
            let _ = CloseHandle(process);
        }
    }
    if stuck.is_empty() { Ok(()) } else { Err(format!("Alpha POS could not be closed (process {stuck:?}). Close it and try again.")) }
}

/// A shortcut to `target`; its icon is `icon` (a brand's .ico) or the program's own.
pub fn create_shortcut(lnk: &Path, target: &Path, dir: &Path, description: &str, icon: Option<&Path>) -> Result<(), String> {
    if let Some(parent) = lnk.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let made = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let icon = Wide::new(icon.unwrap_or(target));
            let (target, dir, description, lnk) = (Wide::new(target), Wide::new(dir), Wide::new(description), Wide::new(lnk));
            link.SetPath(target.pcwstr())?;
            link.SetWorkingDirectory(dir.pcwstr())?;
            link.SetIconLocation(icon.pcwstr(), 0)?;
            link.SetDescription(description.pcwstr())?;
            link.cast::<IPersistFile>()?.Save(lnk.pcwstr(), true)
        })();
        if com.is_ok() {
            CoUninitialize();
        }
        made.map_err(|e| e.to_string())
    }
}

/// The program a shortcut opens, or None when it cannot be read.
pub fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let read = (|| -> windows::core::Result<PathBuf> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?.Load(Wide::new(lnk).pcwstr(), STGM_READ)?;
            let mut buf = [0u16; 1024];
            // 0: the plain long path, environment variables expanded.
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
        })();
        if com.is_ok() {
            CoUninitialize();
        }
        read.ok().filter(|p| !p.as_os_str().is_empty())
    }
}

/// The entry in Settings > Apps > Installed apps.
pub fn register(dir: &Path, app: &Path, uninstaller: &Path, version: &str, size_kb: u32, name: &str, icon: Option<&Path>) -> Result<(), String> {
    let uninstall = format!("\"{}\" --uninstall", uninstaller.display());
    let strings = [
        ("DisplayName", name.to_string()),
        ("DisplayVersion", version.to_string()),
        ("Publisher", install::APP_NAME.to_string()),
        ("DisplayIcon", format!("{},0", icon.unwrap_or(app).display())),
        ("InstallLocation", dir.display().to_string()),
        ("InstallDate", {
            let t = unsafe { GetLocalTime() };
            format!("{:04}{:02}{:02}", t.wYear, t.wMonth, t.wDay)
        }),
        ("QuietUninstallString", format!("{uninstall} /S")),
        ("UninstallString", uninstall),
    ];
    let numbers = [("EstimatedSize", size_kb), ("NoModify", 1), ("NoRepair", 1)];
    unsafe {
        let mut key = HKEY::default();
        let created = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            Wide::new(UNINSTALL_KEY).pcwstr(),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        registry_ok(created, "create the uninstall entry")?;
        let mut result = Ok(());
        for (name, value) in &strings {
            let data = Wide::new(value);
            let bytes = std::slice::from_raw_parts(data.0.as_ptr().cast::<u8>(), data.0.len() * 2);
            result = result.and(registry_ok(RegSetValueExW(key, Wide::new(name).pcwstr(), None, REG_SZ, Some(bytes)), name));
        }
        for (name, value) in numbers {
            let bytes = value.to_le_bytes();
            result = result.and(registry_ok(RegSetValueExW(key, Wide::new(name).pcwstr(), None, REG_DWORD, Some(&bytes)), name));
        }
        let _ = RegCloseKey(key);
        result
    }
}

pub fn unregister() -> Result<(), String> {
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, Wide::new(UNINSTALL_KEY).pcwstr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        status => registry_ok(status, "remove the uninstall entry"),
    }
}

fn registry_ok(status: WIN32_ERROR, what: &str) -> Result<(), String> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Could not write the registry ({what}): {}", windows::core::Error::from(status.to_hresult()).message()))
    }
}

/// The version already installed for this user, if any.
pub fn installed_version() -> Option<String> {
    let mut buf = [0u16; 128];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            Wide::new(UNINSTALL_KEY).pcwstr(),
            Wide::new("DisplayVersion").pcwstr(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let len = buf.iter().take(size as usize / 2).position(|&c| c == 0).unwrap_or(0);
    (status == ERROR_SUCCESS && len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}

pub fn launch(exe: &Path, dir: &Path) -> Result<(), String> {
    std::process::Command::new(exe)
        // A restart: the app waits for a till that is still closing
        // instead of bringing it to the front and quitting.
        .arg("--relaunch")
        .current_dir(dir)
        .spawn()
        .map(drop)
        .map_err(|e| format!("Could not start Alpha POS: {e}"))
}

/// Moves this (running) exe out of `dir` and deletes it after it exits.
pub fn self_delete_outside(dir: &Path) -> Result<(), String> {
    self_replace::self_delete_outside_path(dir).map_err(|e| e.to_string())
}

/// Runs the till server's Inno installer silently (ONE_APP.md §1) and waits,
/// calling `tick` with the time it has run so far; its exit code.
pub fn run_engine_installer(exe: &Path, log_file: &Path, tick: &mut dyn FnMut(Duration)) -> Result<i32, String> {
    use std::os::windows::process::CommandExt;
    let started = Instant::now();
    // Passed as written: Inno reads its own command line (no \" escapes).
    let mut child = std::process::Command::new(exe)
        .raw_arg("/VERYSILENT")
        .raw_arg("/SUPPRESSMSGBOXES")
        .raw_arg("/NORESTART")
        .raw_arg("/TASKS=\"!desktopicon\"")
        .raw_arg("/HEADLESS=1")
        .raw_arg(format!("/LOG=\"{}\"", log_file.display()))
        .spawn()
        .map_err(|e| format!("The till server's installer could not be started: {e}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.code().unwrap_or(-1)),
            Ok(None) => {}
            Err(e) => return Err(format!("The till server's installer could not be watched: {e}")),
        }
        tick(started.elapsed());
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// Whether process `pid` still runs.
pub fn process_alive(pid: u32) -> bool {
    use windows::Win32::System::Threading::GetExitCodeProcess;
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(process, &mut code).is_ok() && code == 259; // STILL_ACTIVE
        let _ = CloseHandle(process);
        alive
    }
}

/// False when another Alpha POS Setup is already running for this user.
pub fn single_instance() -> bool {
    // The handle stays open until the process exits, which is the point.
    match unsafe { CreateMutexW(None, false, Wide::new(r"Local\AlphaPOS-Setup").pcwstr()) } {
        Ok(_) => (unsafe { GetLastError() }) != ERROR_ALREADY_EXISTS,
        Err(_) => true,
    }
}

/// The main screen's scale (1.0 = 96 dpi), before any window exists.
pub fn system_scale() -> f32 {
    (unsafe { GetDpiForSystem() }.max(96)) as f32 / 96.0
}

pub fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// For errors before any window exists.
pub fn error_box(text: &str) {
    let (text, title) = (Wide::new(text), Wide::new("Alpha POS Setup"));
    unsafe { MessageBoxW(None, text.pcwstr(), title.pcwstr(), MB_OK | MB_ICONERROR) };
}

/// winit hook: the exe's own icon (crisp at every size) and a window centred
/// on the main screen.
pub fn window_attributes(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
    use winit::window::Icon;

    let scale = f64::from(unsafe { GetDpiForSystem() }.max(96)) / 96.0;
    let icon = |px: f64| {
        let px = (px * scale).round() as u32;
        if let Some((rgba, w, h)) = crate::brand_icon(px) {
            return Icon::from_rgba(rgba, w, h).ok();
        }
        Icon::from_resource(1, Some(PhysicalSize::new(px, px))).ok()
    };
    let mut attrs = attrs.with_window_icon(icon(16.0)).with_taskbar_icon(icon(32.0));
    if let Some(size) = attrs.inner_size {
        let size = size.to_physical::<i32>(scale);
        let mut area = RECT::default();
        let found = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        if found.is_ok() {
            let x = area.left + (area.right - area.left - size.width) / 2;
            let y = area.top + (area.bottom - area.top - size.height) / 2;
            attrs = attrs.with_position(PhysicalPosition::new(x.max(area.left), y.max(area.top)));
        }
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_reads_back_the_program_it_opens() {
        let dir = std::env::temp_dir().join(format!("alpha-pos-setup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let till = dir.join("alpha-pos.exe");
        std::fs::write(&till, b"MZ").unwrap();
        let lnk = dir.join("Alpha POS.lnk");
        create_shortcut(&lnk, &till, &dir, "test", None).unwrap();
        let read = shortcut_target(&lnk).expect("the target");
        assert_eq!(read.to_string_lossy().to_lowercase(), till.to_string_lossy().to_lowercase());
        assert!(shortcut_target(&dir.join("missing.lnk")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
