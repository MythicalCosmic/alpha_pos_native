//! The setup window: one screen per step, the work on a background thread.

use std::sync::Arc;

use slint::{CloseRequestResponse, ComponentHandle, SharedString};

use crate::install::{self, Job, Options, Outcome};
use crate::overlay::Overlay;
use crate::{Look, SetupWindow, Step, sys};

/// Shows the window until the user closes it; returns the exit code.
pub fn run(job: Job, overlay: Option<Arc<Overlay>>) -> i32 {
    let selected = slint::BackendSelector::new().with_winit_window_attributes_hook(sys::window_attributes).select();
    let ui = match selected.map_err(|e| e.to_string()).and_then(|()| SetupWindow::new().map_err(|e| e.to_string())) {
        Ok(ui) => ui,
        Err(e) => return fatal(&format!("The setup window could not be opened: {e}")),
    };

    let paths = sys::paths();
    dress(&ui, overlay.as_deref(), sys::system_scale());
    ui.set_version(crate::VERSION.into());
    ui.set_uninstall(job == Job::Uninstall);
    ui.set_install_path(paths.as_ref().map(|p| p.dir.display().to_string()).unwrap_or_default().into());
    ui.set_installed_version(sys::installed_version().unwrap_or_default().into());
    ui.set_log_path(install::log_path().display().to_string().into());
    ui.set_step(match (&paths, job) {
        (Err(e), _) => {
            ui.set_message(e.as_str().into());
            Step::Failed
        }
        (Ok(_), Job::Install) => Step::Welcome,
        (Ok(_), Job::Uninstall) => Step::ConfirmRemove,
    });

    ui.on_proceed({
        let ui = ui.as_weak();
        let overlay = overlay.clone();
        move || {
            let Some(window) = ui.upgrade() else { return };
            // A main till or a terminal? Asked before anything is installed.
            if job == Job::Install && window.get_has_engine() && window.get_role().is_empty() && window.get_step() == Step::Welcome {
                window.set_step(Step::Role);
                return;
            }
            start(&ui, job, false, overlay.clone(), false)
        }
    });
    ui.on_pick_role({
        let ui = ui.as_weak();
        let overlay = overlay.clone();
        move |role| {
            if let Some(window) = ui.upgrade() {
                install::log(&format!("this PC is set up as a {role}"));
                window.set_role(role);
            }
            start(&ui, job, false, overlay.clone(), false)
        }
    });
    ui.on_back({
        let ui = ui.as_weak();
        move || {
            if let Some(window) = ui.upgrade() {
                window.set_step(Step::Welcome);
            }
        }
    });
    ui.on_till_only({
        let ui = ui.as_weak();
        let overlay = overlay.clone();
        move || start(&ui, job, true, overlay.clone(), true)
    });
    ui.on_close_app_and_continue({
        let ui = ui.as_weak();
        let overlay = overlay.clone();
        move || start(&ui, job, true, overlay.clone(), false)
    });
    ui.on_open_app(|| {
        let opened = sys::paths().and_then(|p| sys::launch(&p.app(), &p.dir));
        if let Err(e) = opened {
            install::log(&e);
        }
        let _ = slint::quit_event_loop();
    });
    ui.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    ui.window().on_close_requested({
        let ui = ui.as_weak();
        move || match ui.upgrade() {
            // Never leave a half-done install behind.
            Some(ui) if ui.get_step() == Step::Working => CloseRequestResponse::KeepWindowShown,
            _ => CloseRequestResponse::HideWindow,
        }
    });

    // Keep the logo pixel-exact when the window lands on (or moves to) a
    // screen with another scale.
    let logo_timer = slint::Timer::default();
    logo_timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(250), {
        let ui = ui.as_weak();
        let shown = std::cell::Cell::new(sys::system_scale());
        let overlay = overlay.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                let scale = ui.window().scale_factor();
                if scale != shown.get() {
                    shown.set(scale);
                    ui.set_logo(crate::logo_for(overlay.as_deref(), scale));
                }
            }
        }
    });

    if let Err(e) = ui.run() {
        return fatal(&format!("The setup window failed: {e}"));
    }
    match ui.get_step() {
        Step::Done | Step::Removed => 0,
        Step::Failed => 1,
        _ => 2,
    }
}

/// The brand of the overlay on the setup's own screens (name, colours,
/// mark), and what it installs; nothing changes without one.
pub fn dress(ui: &SetupWindow, overlay: Option<&Overlay>, scale: f32) {
    ui.set_logo(crate::logo_for(overlay, scale));
    let Some(o) = overlay else { return };
    ui.set_tall(o.engine.is_some());
    ui.set_has_engine(o.engine.is_some());
    ui.set_role(o.presets.role.clone().into());
    let Some(pack) = &o.brand else { return };
    let look = ui.global::<Look>();
    let info = &pack.info;
    look.set_name(info.product_name.clone().into());
    look.set_band(false);
    look.set_powered_by(info.powered_by);
    if let Some(primary) = info.primary {
        let c = crate::overlay::colors(primary, info.on_primary, info.paper);
        let rgb = |v: u32| slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        look.set_accent(rgb(c.accent));
        look.set_accent_hover(rgb(c.accent_hover));
        look.set_accent_pressed(rgb(c.accent_pressed));
        look.set_accent_soft(rgb(c.accent_soft));
        look.set_on_accent(rgb(c.on_accent));
        look.set_text(rgb(c.text));
        look.set_line(rgb(c.line));
        look.set_field(rgb(c.field));
        look.set_footer(rgb(c.footer));
        look.set_track(rgb(c.accent_soft));
    }
}

fn start(ui: &slint::Weak<SetupWindow>, job: Job, close_app: bool, overlay: Option<Arc<Overlay>>, skip_engine: bool) {
    let Some(window) = ui.upgrade() else { return };
    window.set_progress(0.0);
    window.set_status("Preparing…".into());
    window.set_step(Step::Working);
    let role = window.get_role().to_string();
    let ui = ui.clone();
    std::thread::spawn(move || {
        let report = |fraction: f32, status: &str| {
            let status = SharedString::from(status);
            let _ = ui.upgrade_in_event_loop(move |ui| {
                ui.set_progress(fraction);
                ui.set_status(status);
            });
        };
        let opts = Options { overlay: overlay.as_deref(), role, skip_engine };
        let result = install::run(job, close_app, &report, &opts);
        let _ = ui.upgrade_in_event_loop(move |ui| match result {
            Ok(Outcome::AppRunning) => ui.set_step(Step::Running),
            Ok(Outcome::Done(warnings)) => {
                ui.set_notice(warnings.join("\n").into());
                ui.set_engine_failed(skip_engine);
                ui.set_step(if job == Job::Install { Step::Done } else { Step::Removed });
            }
            Err(e) => {
                install::log(&format!("failed: {}", e.message));
                ui.set_engine_failed(e.engine);
                ui.set_message(e.message.into());
                ui.set_step(Step::Failed);
            }
        });
    });
}

fn fatal(message: &str) -> i32 {
    install::log(message);
    sys::error_box(message);
    1
}
