// Alpha POS: the till app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//   alpha-pos                      the normal window
//   alpha-pos --snapshot <dir>     renders screens headless to PNG (design review, CI)
//   alpha-pos --drive <dir> <user> <pin>   drives the real app against a till, headless
//   alpha-pos --relaunch           a restart (crash, software drawing, update):
//                                  waits for the closing till instead of
//                                  bringing it to the front
//   alpha-pos --drive-server <dir> <user> <pin>
//                                  drives the first-run wizard, a main till's
//                                  start-up and Settings → Till server against
//                                  tools/fake-engine.py, headless
//   … --brand-pack <pack>          dresses the till as a brand pack (a folder or a
//                                  .alphabrand file; also ALPHA_POS_BRAND_PACK)
// ALPHA_POS_SERVER=http://host:port overrides the till address (development);
// ALPHA_POS_ENGINE_DATA / ALPHA_POS_ENGINE_EXE where the till server lives.

mod brand;
mod config;
mod controller;
mod demo;
mod engine;
mod errors;
mod harness;
mod i18n;
mod i18n_tr;
mod instance;
mod logfile;
mod menu;
mod phone;
mod receipts;
mod snapshot;
mod sound;
mod theme;
mod worker;

use std::time::{Duration, Instant};

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The cafe's brand (a brand pack, else the build's kit), and its clock
    // and money (Istanbul at Sultan Tandir), before any thread or log line
    // reads them.
    brand::apply();
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--drive-server") {
        logfile::init();
        let dir = args.get(pos + 1).cloned().unwrap_or_else(|| "drive-server".into());
        return harness::run_server(&dir, &args);
    }
    if let Some(pos) = args.iter().position(|a| a == "--drive") {
        logfile::init();
        let dir = args.get(pos + 1).cloned().unwrap_or_else(|| "drive".into());
        return harness::run(&dir, &args);
    }
    if let Some(pos) = args.iter().position(|a| a == "--snapshot") {
        let dir = args.get(pos + 1).cloned().unwrap_or_else(|| "snapshots".into());
        return snapshot::run(&dir, &args);
    }

    logfile::init();
    let relaunch = args.iter().any(|a| a == "--relaunch");
    // A till that is closing (crash, restart, update) gets a minute to go.
    if !instance::claim(if relaunch { Duration::from_secs(60) } else { Duration::ZERO }) {
        log::info!("Alpha POS is already open on this PC: bringing it to the front");
        instance::focus_running();
        return Ok(());
    }
    restart_after_crash(&args);

    let mut settings = config::Settings::load();
    log::info!(
        "Alpha POS {} started ({}, {} drawing{})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        if settings.renderer == "software" { "software" } else { "GPU" },
        if relaunch { ", restarted" } else { "" }
    );
    // Old graphics drivers may not run the GPU renderer: such PCs draw in
    // software (smooth enough, and it always works). Chosen before Slint
    // starts and before any other thread exists.
    if settings.renderer == "software" && std::env::var_os("SLINT_BACKEND").is_none() {
        // SAFETY: nothing else runs yet; no thread reads the environment.
        unsafe { std::env::set_var("SLINT_BACKEND", "winit-software") };
    }
    i18n::set_language(&settings.language);
    let ui = AppWindow::new()?;
    // The brand pack's name, colours and pictures (the kit's: as built).
    brand::dress_app(&ui);
    i18n::select_ui_language(&settings.language);
    ui.global::<Nav>().set_screen(Screen::Staff);
    if let Err(e) = ui.show() {
        if settings.renderer != "software" {
            // The GPU window did not open: remember software drawing and
            // start again, once.
            log::warn!("the GPU window did not open ({e}): restarting with software drawing");
            settings.renderer = "software".into();
            settings.save();
            let exe = std::env::current_exe()?;
            std::process::Command::new(exe).args(relaunch_args(&args)).spawn()?;
            logfile::flush();
            return Ok(());
        }
        log::error!("the window did not open, even with software drawing: {e}");
        logfile::flush();
        return Err(e.into());
    }
    // The till fills the screen unless a manager chose a window.
    if !settings.windowed {
        ui.window().set_fullscreen(true);
    }
    // Closing the till closes the app, the customer display included; while
    // someone is signed in it asks first (Alt+F4 by accident).
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        let signed_in = weak.upgrade().is_some_and(|ui| !matches!(ui.global::<Nav>().get_screen(), Screen::Staff | Screen::Pin | Screen::Connect));
        if signed_in {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Nav>().set_confirm_quit(true);
            }
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    ui.global::<Nav>().on_quit(|| {
        log::info!("closed by the cashier");
        let _ = slint::quit_event_loop();
    });
    // The brand kit's splash (if it has one) over the first seconds: still
    // on a PC with animations off or drawing without the graphics card, and
    // never on a restart (the cashier wants the till back at once).
    let splash_lite = settings.motion <= 0.0 || settings.renderer == "software";
    let _app = controller::App::start(&ui, settings);
    if !relaunch {
        let splash = ui.global::<Splash>();
        splash.set_lite(splash_lite);
        splash.set_shown(true);
    }
    let run = slint::run_event_loop();
    match &run {
        Ok(()) => log::info!("Alpha POS closed"),
        Err(e) => log::error!("the event loop stopped: {e}"),
    }
    logfile::flush();
    Ok(run?)
}

/// The same command line, marked as a restart.
fn relaunch_args(args: &[String]) -> Vec<String> {
    let mut out: Vec<String> = args.iter().skip(1).filter(|a| *a != "--relaunch").cloned().collect();
    out.push("--relaunch".into());
    out
}

/// A crash of the till's window starts the till again, so a busy cashier is
/// not left without it. Only after a minute of running: a till that crashes
/// as it starts would otherwise restart forever. The crash itself is already
/// written down by the log's hook.
fn restart_after_crash(args: &[String]) {
    let started = Instant::now();
    let args = relaunch_args(args);
    let logged = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        logged(info);
        let ui_thread = std::thread::current().name() == Some("main");
        if ui_thread
            && started.elapsed() > Duration::from_secs(60)
            && let Ok(exe) = std::env::current_exe()
            && std::process::Command::new(exe).args(&args).spawn().is_ok()
        {
            log::warn!("starting Alpha POS again after the crash");
            logfile::flush();
        }
    }));
}
