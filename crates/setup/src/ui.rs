//! The setup window: one screen per step, the work on a background thread.

use slint::{CloseRequestResponse, ComponentHandle, SharedString};

use crate::install::{self, Job, Outcome};
use crate::{SetupWindow, Step, sys};

/// Shows the window until the user closes it; returns the exit code.
pub fn run(job: Job) -> i32 {
    let selected = slint::BackendSelector::new().with_winit_window_attributes_hook(sys::window_attributes).select();
    let ui = match selected.map_err(|e| e.to_string()).and_then(|()| SetupWindow::new().map_err(|e| e.to_string())) {
        Ok(ui) => ui,
        Err(e) => return fatal(&format!("The setup window could not be opened: {e}")),
    };

    let paths = sys::paths();
    ui.set_logo(crate::logo(sys::system_scale()));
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
        move || start(&ui, job, false)
    });
    ui.on_close_app_and_continue({
        let ui = ui.as_weak();
        move || start(&ui, job, true)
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
        move || {
            if let Some(ui) = ui.upgrade() {
                let scale = ui.window().scale_factor();
                if scale != shown.get() {
                    shown.set(scale);
                    ui.set_logo(crate::logo(scale));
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

fn start(ui: &slint::Weak<SetupWindow>, job: Job, close_app: bool) {
    let Some(window) = ui.upgrade() else { return };
    window.set_progress(0.0);
    window.set_status("Preparing…".into());
    window.set_step(Step::Working);
    let ui = ui.clone();
    std::thread::spawn(move || {
        let report = |fraction: f32, status: &str| {
            let status = SharedString::from(status);
            let _ = ui.upgrade_in_event_loop(move |ui| {
                ui.set_progress(fraction);
                ui.set_status(status);
            });
        };
        let result = install::run(job, close_app, &report);
        let _ = ui.upgrade_in_event_loop(move |ui| match result {
            Ok(Outcome::AppRunning) => ui.set_step(Step::Running),
            Ok(Outcome::Done(warnings)) => {
                ui.set_notice(warnings.join("\n").into());
                ui.set_step(if job == Job::Install { Step::Done } else { Step::Removed });
            }
            Err(e) => {
                install::log(&format!("failed: {e}"));
                ui.set_message(e.into());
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
