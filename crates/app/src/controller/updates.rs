//! Updates: the app reads a small manifest at the address set in Settings
//! (version, installer URL, SHA-256, notes), shows "Update" in the top bar
//! when a newer version exists, and a manager installs it: the installer is
//! downloaded, its SHA-256 checked, then run silently (`/S --launch`), which
//! closes this app and starts the new one.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use alpha_pos_api::UpdateManifest;
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, SharedString, TimerMode};

use super::App;
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Prefs, Session};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
pub(super) struct UpdateState {
    manifest: Option<UpdateManifest>,
    busy: bool,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let p = ui.global::<Prefs>();
    p.set_update_url(app.settings.borrow().update_url.clone().into());
    on!(app, p, on_set_update_url, |app, url| {
        let url = url.trim().to_string();
        app.ui().global::<Prefs>().set_update_url(url.clone().into());
        let mut s = app.settings.borrow_mut();
        if s.update_url != url {
            s.update_url = url;
            s.save();
        }
    });
    on!(app, p, on_check_update, |app| app.check_update(true));
    on!(app, p, on_install_update, |app| app.install_update());

    // A first look a little after start, then every six hours.
    let weak = Rc::downgrade(app);
    app.update_tick.start(TimerMode::Repeated, Duration::from_secs(6 * 3600), move || {
        if let Some(app) = weak.upgrade() {
            app.check_update(false);
        }
    });
    let weak = Rc::downgrade(app);
    slint::Timer::single_shot(Duration::from_secs(20), move || {
        if let Some(app) = weak.upgrade() {
            app.check_update(false);
        }
    });
}

impl App {
    fn check_update(self: &Rc<Self>, by_hand: bool) {
        let url = self.settings.borrow().update_url.clone();
        let ui = self.ui();
        let p = ui.global::<Prefs>();
        if url.is_empty() {
            if by_hand {
                p.set_update_state("failed".into());
                p.set_update_note(tr("Avval yangilanish manzilini kiriting", "Сначала укажите адрес обновлений", "Type the update address first"));
            }
            return;
        }
        if self.updates.borrow().busy {
            return;
        }
        p.set_update_state("checking".into());
        p.set_update_note(SharedString::new());
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Slow,
            move || alpha_pos_api::update_manifest(&url),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let p = ui.global::<Prefs>();
                match res {
                    Ok(m) if newer(&m.version, VERSION) => {
                        log::info!("update v{} is out (this is v{VERSION})", m.version);
                        p.set_update_state("available".into());
                        p.set_update_version(format!("v{}", m.version).into());
                        let notes = if m.notes.trim().is_empty() { String::new() } else { format!("\n{}", m.notes.trim()) };
                        p.set_update_note(
                            format!("{} v{} → v{}{notes}", tr("Yangi versiya bor:", "Есть новая версия:", "A new version is out:"), VERSION, m.version).into(),
                        );
                        ui.global::<Session>().set_update(format!("v{}", m.version).into());
                        app.updates.borrow_mut().manifest = Some(m);
                    }
                    Ok(_) => {
                        p.set_update_state("latest".into());
                        p.set_update_note(format!("{} (v{VERSION})", tr("Bu soʻnggi versiya", "Это последняя версия", "This is the latest version")).into());
                        ui.global::<Session>().set_update(SharedString::new());
                    }
                    Err(e) => {
                        log::warn!("update check failed: {e}");
                        p.set_update_state(if by_hand { "failed" } else { "" }.into());
                        p.set_update_note(if by_hand { e.to_string().into() } else { SharedString::new() });
                    }
                }
            },
        );
    }

    fn install_update(self: &Rc<Self>) {
        if !self.can("settings.manage") {
            self.toast(&tr("Yangilashni faqat menejer oʻrnatadi", "Обновление ставит только менеджер", "Only a manager can install updates"), "bad");
            return;
        }
        if !cfg!(windows) {
            self.toast(&tr("Yangilanish faqat Windowsda oʻrnatiladi", "Обновление ставится только в Windows", "Updates install on Windows only"), "bad");
            return;
        }
        let Some(m) = self.updates.borrow().manifest.clone() else {
            return;
        };
        if !m.url.starts_with("https://") || m.sha256.len() != 64 {
            self.toast(
                &tr(
                    "Manifest notoʻgʻri: https manzil va SHA-256 kerak",
                    "Неверный манифест: нужны https-адрес и SHA-256",
                    "Bad manifest: an https address and a SHA-256 are needed",
                ),
                "bad",
            );
            return;
        }
        self.updates.borrow_mut().busy = true;
        log::info!("downloading update v{} from {}", m.version, m.url);
        let ui = self.ui();
        let p = ui.global::<Prefs>();
        p.set_update_state("downloading".into());
        p.set_update_progress(0.0);
        let path = std::env::temp_dir().join(format!("AlphaPOS-Setup-{}.exe", m.version.replace(['/', '\\'], "")));
        // Progress travels as a fraction in an atomic, read by a timer.
        let progress = Arc::new(AtomicU32::new(0));
        let seen = progress.clone();
        let weak_ui = self.ui.clone();
        let poll = slint::Timer::default();
        poll.start(TimerMode::Repeated, Duration::from_millis(200), move || {
            if let Some(ui) = weak_ui.upgrade() {
                ui.global::<Prefs>().set_update_progress(f32::from_bits(seen.load(Ordering::Relaxed)));
            }
        });
        let weak = Rc::downgrade(self);
        let target = path.clone();
        spawn(
            Lane::Slow,
            move || -> Result<(), String> {
                alpha_pos_api::download(&m.url, &target, &|done, total| {
                    if let Some(t) = total.filter(|t| *t > 0) {
                        progress.store(((done as f32) / (t as f32)).min(1.0).to_bits(), Ordering::Relaxed);
                    }
                })
                .map_err(|e| e.to_string())?;
                let bytes = std::fs::read(&target).map_err(|e| e.to_string())?;
                let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
                if !digest.eq_ignore_ascii_case(m.sha256.trim()) {
                    let _ = std::fs::remove_file(&target);
                    return Err("SHA-256".into());
                }
                Ok(())
            },
            move |res| {
                drop(poll);
                let Some(app) = weak.upgrade() else { return };
                app.updates.borrow_mut().busy = false;
                let ui = app.ui();
                let p = ui.global::<Prefs>();
                match res {
                    Ok(()) => {
                        // The installer closes this app, installs, starts the new one.
                        match std::process::Command::new(&path).args(["/S", "--launch"]).spawn() {
                            Ok(_) => {
                                log::info!("update checked (SHA-256 ok): running {} /S --launch", path.display());
                                p.set_update_note(tr(
                                    "Oʻrnatilmoqda… dastur qayta ochiladi",
                                    "Устанавливается… программа перезапустится",
                                    "Installing… the app will restart",
                                ));
                                let _ = slint::quit_event_loop();
                            }
                            Err(e) => {
                                log::warn!("cannot start the update installer: {e}");
                                p.set_update_state("failed".into());
                                p.set_update_note(e.to_string().into());
                            }
                        }
                    }
                    Err(e) if e == "SHA-256" => {
                        log::warn!("the update download does not match the manifest's SHA-256: not installed");
                        p.set_update_state("failed".into());
                        p.set_update_note(tr(
                            "Yuklangan fayl manifestdagi SHA-256 ga mos emas — oʻrnatilmadi",
                            "Скачанный файл не совпадает с SHA-256 из манифеста — не установлен",
                            "The download does not match the manifest's SHA-256: not installed",
                        ));
                    }
                    Err(e) => {
                        log::warn!("update download failed: {e}");
                        p.set_update_state("failed".into());
                        p.set_update_note(e.into());
                    }
                }
            },
        );
    }
}

/// Whether version `a` ("0.2.10") is newer than `b` ("0.2.9").
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.trim().trim_start_matches('v').split(['.', '-']).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p > q;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.2.10", "0.2.9"));
        assert!(newer("v1.0", "0.9.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
    }
}
