// Alpha POS Setup: a per-user Windows installer that carries the app inside.
//
//   AlphaPOS-Setup.exe                      install, with a small window
//   AlphaPOS-Setup.exe /S                   silent install for scripted rollouts
//   AlphaPOS-Setup.exe /S --launch          silent install, then start Alpha POS (self-update)
//   AlphaPOS-Setup.exe --uninstall [/S]     remove the app, its shortcuts and its
//                                           "Installed apps" entry; the settings in
//                                           %APPDATA%\AlphaPOS-Kassa are kept
//   AlphaPOS-Setup.exe --snapshot <png> [--scale 2] [--overlay <file>]
//                                           renders every screen headless to PNGs
//                                           (with an overlay: as that branded setup)
//
// A branded setup carries an overlay after its exe (BRAND_PACK.md §3): a
// brand pack, the till server's installer and presets (install.json). With
// the server inside it asks «main till or terminal?» (or takes install.json's
// role) and on a main till installs the server silently first. In silent mode
// `/S --main` or `/S --terminal` answer that question (default: install.json's
// role, else main when the server is already installed on this PC).
//
// Installs to %LOCALAPPDATA%\Programs\Alpha POS (no admin rights). A running
// Alpha POS is closed first (silent mode closes it without asking). Exit code
// 0 = done, 1 = failed, 2 = cancelled, 3 = another setup is already running;
// from cmd use `start /wait AlphaPOS-Setup.exe /S`. Each run appends to
// %TEMP%\AlphaPOS-Setup.log.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod install;
mod overlay;
mod payload;
mod snapshot;
#[cfg_attr(windows, path = "sys_windows.rs")]
#[cfg_attr(not(windows), path = "sys_other.rs")]
mod sys;
mod ui;

slint::include_modules!();

/// The Alpha POS version inside this installer.
pub const VERSION: &str = env!("ALPHA_POS_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |names: &[&str]| args.iter().any(|a| names.iter().any(|n| a.eq_ignore_ascii_case(n)));

    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        let out = args.get(i + 1).map_or("setup.png", String::as_str);
        let scale = args.iter().position(|a| a == "--scale").and_then(|i| args.get(i + 1)).and_then(|s| s.parse::<f32>().ok()).unwrap_or(1.0);
        let overlay = args.iter().position(|a| a == "--overlay").and_then(|i| args.get(i + 1)).and_then(|p| overlay::Overlay::read(std::path::Path::new(p)));
        if let Err(e) = snapshot::run(out, scale, overlay) {
            eprintln!("snapshot: {e}");
            std::process::exit(1);
        }
        return;
    }

    let exe = std::env::current_exe().unwrap_or_default();
    let exe_name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    // self-replace's deletion helper (a copy of this exe) exits before main;
    // should that ever fail, it must not show a setup window.
    if exe_name.ends_with(".__selfdelete__.exe") {
        return;
    }
    // Double-clicking the installed uninstall.exe means "remove".
    let job = if flag(&["--uninstall", "/uninstall"]) || exe_name == install::UNINSTALL_EXE { install::Job::Uninstall } else { install::Job::Install };
    let silent = flag(&["/S", "--silent"]);
    install::log(&format!("{} {VERSION} started, args {args:?}", job.name()));
    if !sys::single_instance() {
        install::log("another Alpha POS Setup is already running");
        std::process::exit(3);
    }
    // The overlay of this very exe (a branded setup), if any.
    let overlay = overlay::Overlay::read(&exe).map(std::sync::Arc::new);
    if let Some(pack) = overlay.as_ref().and_then(|o| o.brand.as_ref())
        && let Some(mark) = pack.file("mark.png")
    {
        let _ = BRAND_MARK.set(mark.to_vec());
    }
    let code = if silent {
        let role = if flag(&["--main"]) {
            "main".to_string()
        } else if flag(&["--terminal"]) {
            "terminal".to_string()
        } else {
            match overlay.as_ref().map(|o| o.presets.role.clone()).filter(|r| !r.is_empty()) {
                Some(role) => role,
                // An upgrade of a PC that already runs the server keeps it current.
                None if sys::paths().is_ok_and(|p| p.engine_exe.is_file()) => "main".into(),
                None => String::new(),
            }
        };
        install::run_silent(job, &install::Options { overlay: overlay.as_deref(), role, skip_engine: false })
    } else {
        ui::run(job, overlay)
    };
    install::log(&format!("{} finished, exit code {code}", job.name()));
    // `--launch`: the app updating itself wants to be running again afterwards.
    if code == 0 && silent && job == install::Job::Install && flag(&["--launch"]) {
        if let Ok(paths) = sys::paths() {
            if let Err(e) = sys::launch(&paths.app(), &paths.dir) {
                install::log(&format!("could not start Alpha POS again: {e}"));
            }
        }
    }
    std::process::exit(code);
}

/// Logical size of the logo in ui/setup.slint.
const LOGO_PX: f32 = 56.0;

/// The brand's mark (mark.png) when this setup carries a brand pack.
static BRAND_MARK: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// The logo for `scale`: the brand's mark, else the kit's.
pub fn logo_for(overlay: Option<&overlay::Overlay>, scale: f32) -> slint::Image {
    let mark = overlay.and_then(|o| o.brand.as_ref()).and_then(|b| b.file("mark.png"));
    match mark.and_then(|png| scaled(png, (LOGO_PX * scale).round() as usize)) {
        Some((pixels, size)) => {
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pixels, size as u32, size as u32);
            slint::Image::from_rgba8(buffer)
        }
        None => logo(scale),
    }
}

/// The window and taskbar icon at `px` pixels, from the brand's mark.
pub fn brand_icon(px: u32) -> Option<(Vec<u8>, u32, u32)> {
    let (pixels, size) = scaled(BRAND_MARK.get()?, px as usize)?;
    Some((pixels, size as u32, size as u32))
}

/// A square PNG decoded and area-averaged to `size` px (RGBA).
fn scaled(png_bytes: &[u8], size: usize) -> Option<(Vec<u8>, usize)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    let rgba: Vec<u8> = match frame.color_type {
        png::ColorType::Rgba => buf[..frame.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..frame.buffer_size()].chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf[..frame.buffer_size()].chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf[..frame.buffer_size()].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    let size = size.clamp(16, w.min(h));
    Some((downscale(&rgba, w, h, size), size))
}

/// The logo at exactly its on-screen pixel size for `scale`, area-averaged
/// from the 256 px PNG build.rs took out of the app icon: the software
/// renderer then draws it 1:1 instead of resampling it coarsely.
pub fn logo(scale: f32) -> slint::Image {
    static PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/logo.png"));
    let decode = || -> Result<slint::Image, png::DecodingError> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(PNG)).read_info()?;
        let mut rgba = vec![0; reader.output_buffer_size().unwrap_or(0)];
        let frame = reader.next_frame(&mut rgba)?;
        let (w, h) = (frame.width as usize, frame.height as usize);
        let size = ((LOGO_PX * scale).round() as usize).clamp(16, w.min(h));
        let pixels = downscale(&rgba[..frame.buffer_size()], w, h, size);
        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pixels, size as u32, size as u32);
        Ok(slint::Image::from_rgba8(buffer))
    };
    decode().unwrap_or_default()
}

/// Box filter with fractional coverage, in premultiplied alpha.
fn downscale(rgba: &[u8], w: usize, h: usize, size: usize) -> Vec<u8> {
    let taps = |from: usize| -> Vec<(usize, Vec<f32>)> {
        let step = from as f32 / size as f32;
        (0..size)
            .map(|i| {
                let (start, end) = (i as f32 * step, (i + 1) as f32 * step);
                let first = start.floor() as usize;
                let weights = (first..(end.ceil() as usize).min(from)).map(|j| (end.min(j as f32 + 1.0) - start.max(j as f32)).max(0.0) / step).collect();
                (first, weights)
            })
            .collect()
    };
    let pre: Vec<[f32; 4]> = rgba
        .chunks_exact(4)
        .map(|p| {
            let a = f32::from(p[3]) / 255.0;
            [f32::from(p[0]) * a, f32::from(p[1]) * a, f32::from(p[2]) * a, f32::from(p[3])]
        })
        .collect();
    let (tx, ty) = (taps(w), taps(h));
    let mut rows = vec![[0f32; 4]; size * h];
    for y in 0..h {
        for (x, (first, weights)) in tx.iter().enumerate() {
            let out = &mut rows[y * size + x];
            for (k, wt) in weights.iter().enumerate() {
                let p = pre[y * w + first + k];
                (0..4).for_each(|c| out[c] += p[c] * wt);
            }
        }
    }
    let mut out = Vec::with_capacity(size * size * 4);
    for (first, weights) in &ty {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for (k, wt) in weights.iter().enumerate() {
                let p = rows[(first + k) * size + x];
                (0..4).for_each(|c| acc[c] += p[c] * wt);
            }
            let a = acc[3] / 255.0;
            let unpremul = |v: f32| if a > 0.0 { (v / a).round().clamp(0.0, 255.0) as u8 } else { 0 };
            out.extend([unpremul(acc[0]), unpremul(acc[1]), unpremul(acc[2]), acc[3].round().clamp(0.0, 255.0) as u8]);
        }
    }
    out
}
