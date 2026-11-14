//! One Alpha POS per PC. A second start (a double click on the desktop icon
//! while the till is open) brings the running till to the front and quits,
//! instead of opening another till that would fight the first one for the
//! phones' port, the Telegram bot and the printers.
//!
//! Windows only: a named mutex owned by the running till. When the till
//! ends, even by a crash, Windows releases the mutex, so the next start
//! always gets it. On other systems (the Linux dev machine) every start runs.

use std::time::Duration;

/// Becomes the PC's only till. `wait` is how long to wait for a till that
/// is just closing (a restart after a crash, a switch to software drawing,
/// an update); zero for a normal start. False when another till is open.
#[cfg(windows)]
pub fn claim(wait: Duration) -> bool {
    use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    let name = wide(r"Local\AlphaPOS-Kassa");
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the
    // call. The handle stays open (it is never closed) for as long as the
    // till runs, which is the point; the main thread owns the mutex.
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if mutex.is_null() {
            return true; // cannot tell: never refuse to start the till
        }
        let ms = wait.as_millis().min(u32::MAX as u128) as u32;
        let got = WaitForSingleObject(mutex, ms);
        // WAIT_ABANDONED: the previous till ended without letting go
        // (a crash); the mutex is ours now.
        got == WAIT_OBJECT_0 || got == WAIT_ABANDONED
    }
}

#[cfg(not(windows))]
pub fn claim(_wait: Duration) -> bool {
    true
}

/// Brings the till that is already open to the front.
#[cfg(windows)]
pub fn focus_running() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};

    // The main window: winit's window class with the till's exact title
    // (the customer display's title is longer).
    let (class, title) = (wide("Window Class"), wide("Alpha POS"));
    // SAFETY: both strings are NUL-terminated and outlive the calls; a null
    // window is checked before use.
    unsafe {
        let window = FindWindowW(class.as_ptr(), title.as_ptr());
        if window.is_null() {
            return;
        }
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}

#[cfg(not(windows))]
pub fn focus_running() {}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
