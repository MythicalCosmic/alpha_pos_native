//! `--snapshot <png> [--scale 2]`: every screen rendered with the software
//! renderer into PNGs, with no window and nothing installed (design review).
//! Writes <png> (first screen) and <png stem>-<screen>.png for the others.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError};

use crate::{SetupWindow, Step};

// The clock only moves when told to, so no shot catches an animation midway.
static CLOCK_MS: AtomicU64 = AtomicU64::new(0);

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(CLOCK_MS.load(Ordering::Relaxed))
    }
}

fn settle() {
    CLOCK_MS.fetch_add(5_000, Ordering::Relaxed);
    slint::platform::update_timers_and_animations();
}

type Scene = (&'static str, fn(&SetupWindow));

const SCENES: &[Scene] = &[
    ("", |ui| ui.set_step(Step::Welcome)),
    ("-update", |ui| {
        ui.set_installed_version("0.0.9".into());
        ui.set_step(Step::Welcome);
    }),
    ("-running", |ui| ui.set_step(Step::Running)),
    ("-working", |ui| {
        ui.set_progress(0.62);
        ui.set_status("Copying files…".into());
        ui.set_step(Step::Working);
    }),
    ("-done", |ui| ui.set_step(Step::Done)),
    ("-failed", |ui| {
        ui.set_message("Could not replace alpha-pos.exe: Access is denied. (os error 5)".into());
        ui.set_step(Step::Failed);
    }),
    ("-remove", |ui| {
        ui.set_installed_version("".into());
        ui.set_uninstall(true);
        ui.set_step(Step::ConfirmRemove);
    }),
    ("-removing", |ui| {
        ui.set_progress(0.55);
        ui.set_status("Removing registration…".into());
        ui.set_step(Step::Working);
    }),
    ("-removed", |ui| ui.set_step(Step::Removed)),
];

/// A branded setup that carries the till server: the role question, the
/// server going in, its failure with «Install the till only».
const BRANDED: &[Scene] = &[
    ("-role", |ui| {
        // After the uninstall scenes: an install again.
        ui.set_uninstall(false);
        ui.set_installed_version("".into());
        ui.set_step(Step::Role);
    }),
    ("-main", |ui| {
        ui.set_role("main".into());
        ui.set_step(Step::Welcome);
    }),
    ("-server", |ui| {
        ui.set_progress(0.41);
        ui.set_status("Installing the till server… 1:12".into());
        ui.set_step(Step::Working);
    }),
    ("-server-failed", |ui| {
        ui.set_engine_failed(true);
        ui.set_message(
            "The till server could not be installed: a fatal error while it installed (code 4).\nDetails: C:\\Users\\Dilnoza\\AppData\\Local\\Temp\\AlphaPOS-Server-Setup.log"
                .into(),
        );
        ui.set_step(Step::Failed);
    }),
    ("-main-done", |ui| {
        ui.set_engine_failed(false);
        ui.set_step(Step::Done);
    }),
];

pub fn run(out: &str, scale: f32, overlay: Option<crate::overlay::Overlay>) -> Result<(), Box<dyn std::error::Error>> {
    let base = out.strip_suffix(".png").unwrap_or(out);
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless { window: window.clone() })).map_err(|e| format!("platform: {e:?}"))?;
    let ui = SetupWindow::new()?;
    window.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
    crate::ui::dress(&ui, overlay.as_ref(), scale);
    let height = if overlay.as_ref().is_some_and(|o| o.engine.is_some()) { 440.0 } else { 380.0 };
    window.set_size(PhysicalSize::new((560.0 * scale).round() as u32, (height * scale).round() as u32));
    ui.set_version(crate::VERSION.into());
    ui.set_install_path(r"C:\Users\Dilnoza\AppData\Local\Programs\Alpha POS".into());
    ui.set_log_path(r"C:\Users\Dilnoza\AppData\Local\Temp\AlphaPOS-Setup.log".into());
    ui.show()?;

    let branded = overlay.as_ref().is_some_and(|o| o.engine.is_some());
    let scenes: Vec<&Scene> = SCENES.iter().chain(if branded { BRANDED } else { &[] }).collect();
    for (suffix, scene) in scenes {
        scene(&ui);
        settle();
        let _ = ui.window().take_snapshot()?; // lays out, starts animations
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{base}{suffix}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    Ok(())
}

fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut png = png::Encoder::new(file, w, h);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(rgba)?;
    Ok(())
}
