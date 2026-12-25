// Headless rendering: a software-rendered window with no display, saved as
// PNG. Used for design review and for screenshots in CI.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError};

use crate::AppWindow;
use crate::demo;

// The headless clock only moves when told to, so a snapshot never catches an
// animation half-way.
static CLOCK_MS: AtomicU64 = AtomicU64::new(0);

fn settle() {
    CLOCK_MS.fetch_add(5_000, Ordering::Relaxed);
    slint::platform::update_timers_and_animations();
}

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

/// `--size 1920x1080` (screen pixels, default 1024x768) and `--scale 1.25`
/// (the Windows display scaling, default 1): a laptop at 125 % lays the
/// screens out in 1536x864 points, as the real window does.
pub fn screen_args(args: &[String]) -> ((u32, u32), f32) {
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1));
    let size = value("--size").and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))).unwrap_or((1024, 768));
    let scale = value("--scale").and_then(|s| s.parse::<f32>().ok()).filter(|s| (0.5..=4.0).contains(s)).unwrap_or(1.0);
    (size, scale)
}

/// Gives a headless window the screen's pixels and display scaling.
pub fn set_screen(window: &MinimalSoftwareWindow, size: (u32, u32), scale: f32) {
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: scale });
    window.set_size(PhysicalSize::new(size.0, size.1));
}

pub fn run(dir: &str, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (size, scale) = screen_args(args);
    // "1920x1080" or, scaled, "1920x1080@125".
    let tag = if (scale - 1.0).abs() < 0.001 { format!("{}x{}", size.0, size.1) } else { format!("{}x{}@{}", size.0, size.1, (scale * 100.0).round()) };

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless { window: window.clone() })).map_err(|e| format!("platform: {e:?}"))?;

    std::fs::create_dir_all(dir)?;
    // ALPHA_POS_LANG=uz|ru renders the screens in that language.
    let lang = std::env::var("ALPHA_POS_LANG").unwrap_or_else(|_| "en".into());
    crate::i18n::set_language(&lang);
    let ui = AppWindow::new()?;
    crate::brand::dress_app(&ui);
    crate::i18n::select_ui_language(&lang);
    set_screen(&window, size, scale);
    ui.show()?;

    // The brand kit's start-up splash, frame by frame, over the sign-in it
    // hands over to; then its still version (animations off, software drawing).
    if ui.global::<crate::Brand>().get_splash() {
        demo::fill(&ui, demo::Look::Day);
        demo::login(&ui, false);
        let splash = ui.global::<crate::Splash>();
        splash.set_lite(false);
        splash.set_shown(true);
        settle();
        // The first frame creates the splash: its clock starts here.
        let _ = ui.window().take_snapshot()?;
        let t0 = CLOCK_MS.load(Ordering::Relaxed);
        for ms in [150, 450, 750, 950, 1150, 1450, 1900, 2150, 2300, 2500] {
            CLOCK_MS.store(t0 + ms, Ordering::Relaxed);
            slint::platform::update_timers_and_animations();
            let shot = ui.window().take_snapshot()?;
            let path = format!("{dir}/splash-{ms:04}ms-{tag}.png");
            save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
            println!("{path}");
        }
        splash.set_shown(false);
        settle();
        splash.set_lite(true);
        splash.set_shown(true);
        let _ = ui.window().take_snapshot()?;
        CLOCK_MS.fetch_add(100, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/splash-still-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        splash.set_shown(false);
        splash.set_lite(false);
        settle();
        ui.global::<crate::Nav>().set_screen(crate::Screen::Order);
    }

    for (name, look, state) in [
        ("order-day", demo::Look::Day, demo::State::Busy),
        ("order-night", demo::Look::Night, demo::State::Busy),
        ("order-empty-day", demo::Look::Day, demo::State::Empty),
        ("order-saffron", demo::Look::Saffron, demo::State::Busy),
    ] {
        demo::fill(&ui, look);
        demo::state(&ui, state);
        settle();
        let _ = ui.window().take_snapshot()?; // lays out and starts enter animations
        settle();
        let started = Instant::now();
        let shot = ui.window().take_snapshot()?;
        let took = started.elapsed();
        let path = format!("{dir}/{name}-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}  ({} ms)", took.as_millis());
    }
    // The on-screen keyboard up over the ordering screen: Pay stays in sight.
    {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        let kb = ui.global::<crate::Keyboard>();
        kb.set_hidden(false);
        kb.set_focused(true);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/order-keyboard-day-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        kb.set_focused(false);
    }
    // The menu under the person's name.
    {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        let session = ui.global::<crate::Session>();
        session.set_shift_label(if matches!(crate::brand::flavour(), Some(crate::brand::Kit::Sultan) | None) {
            format!("{} #229 · 12.11.2026 19:21", crate::i18n::tr("Smena", "Смена", "Shift")).into()
        } else {
            "Smena #229 · 12.11.2026 19:21 dan beri".into()
        });
        session.set_menu_open(true);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/user-menu-day-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        session.set_menu_open(false);
    }
    // The pay sheet: one payment, split evenly, by dishes.
    for (name, mode) in [("pay-one-day", 0), ("pay-even-day", 1), ("pay-dishes-day", 2)] {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        ui.global::<crate::Nav>().set_screen(crate::Screen::Order);
        demo::payment(&ui, mode);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/{name}-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        ui.global::<crate::Nav>().set_screen(crate::Screen::Order);
        demo::payment(&ui, 0);
        demo::pay_parts(&ui);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/pay-parts-{}x{}.png", size.0, size.1);
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    ui.global::<crate::Payment>().set_open(false);
    {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        demo::kitchen_board(&ui);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/kitchen-board-{}x{}.png", size.0, size.1);
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        ui.global::<crate::Nav>().set_screen(crate::Screen::Order);
    }
    // The sign-in screens.
    for (name, look, pin) in
        [("login-staff-day", demo::Look::Day, false), ("login-pin-day", demo::Look::Day, true), ("login-staff-night", demo::Look::Night, false)]
    {
        demo::fill(&ui, look);
        demo::login(&ui, pin);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/{name}-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    // The member sheet with the gift shop (Smart Coin only).
    if crate::brand::smart_coin() {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        demo::member_sheet(&ui);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/member-prizes-day-{}x{}.png", size.0, size.1);
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        ui.global::<crate::Member>().set_open(false);
    }
    // A dish's note editor (its ✎), with the on-screen keyboard up.
    {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        demo::note_editor(&ui);
        let kb = ui.global::<crate::Keyboard>();
        kb.set_hidden(false);
        kb.set_focused(true);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/dish-note-day-{}x{}.png", size.0, size.1);
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        kb.set_focused(false);
        ui.global::<crate::Details>().set_open(false);
    }
    // The orders board: a new Telegram delivery waiting for Accept.
    for (name, look, status) in [
        ("orders-telegram-open-day", demo::Look::Day, "OPEN"),
        ("orders-telegram-preparing-day", demo::Look::Day, "PREPARING"),
        ("orders-telegram-open-night", demo::Look::Night, "OPEN"),
    ] {
        demo::fill(&ui, look);
        demo::state(&ui, demo::State::Busy);
        demo::orders_board(&ui, status);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/{name}-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    // Settings → Appearance: this kit's looks.
    {
        demo::fill(&ui, demo::Look::Day);
        demo::settings_looks(&ui, demo::Look::Day);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/settings-looks-day-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        // Settings → Language and → About.
        for (name, section) in [("settings-language", 6), ("settings-about", 7)] {
            demo::settings_section(&ui, section);
            settle();
            let _ = ui.window().take_snapshot()?;
            settle();
            let shot = ui.window().take_snapshot()?;
            let path = format!("{dir}/{name}-day-{tag}.png");
            save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
            println!("{path}");
        }
        ui.global::<crate::Nav>().set_screen(crate::Screen::Order);
    }
    // The licence gate.
    {
        demo::fill(&ui, demo::Look::Day);
        demo::state(&ui, demo::State::Busy);
        demo::licence_gate(&ui, true);
        settle();
        let _ = ui.window().take_snapshot()?;
        settle();
        let shot = ui.window().take_snapshot()?;
        let path = format!("{dir}/licence-day-{tag}.png");
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
        demo::licence_gate(&ui, false);
    }
    // The hall board on the second monitor, as Smart POS drew it.
    ui.hide()?;
    let board = crate::CustomerWindow::new()?;
    crate::brand::dress_display(&board);
    board.show()?;
    for (name, standby, takeover) in [("board-standby", true, ""), ("board", false, ""), ("board-ready", false, "27")] {
        demo::board(&board, standby, takeover);
        settle();
        let _ = board.window().take_snapshot()?;
        settle();
        let shot = board.window().take_snapshot()?;
        let path = format!("{dir}/{name}-{}x{}.png", size.0, size.1);
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    // The mirror: welcome, the order as it is built, thanks.
    crate::theme::set_palette(&board.global::<crate::Theme>(), &crate::theme::palette(demo::Look::Day));
    for (name, state, qr) in [("display-welcome", "idle", true), ("display-order", "order", true), ("display-paid", "paid", false)] {
        demo::mirror(&board, state, qr);
        settle();
        let _ = board.window().take_snapshot()?;
        settle();
        let shot = board.window().take_snapshot()?;
        let path = format!("{dir}/{name}-{}x{}.png", size.0, size.1);
        save_png(&path, shot.width(), shot.height(), shot.as_bytes())?;
        println!("{path}");
    }
    receipt(dir)?;
    pack_report(dir)?;
    Ok(())
}

/// A paid receipt with the brand's logo and fresh-install texts, as an 80 mm
/// printer prints it (576 dots across).
fn receipt(dir: &str) -> Result<(), Box<dyn std::error::Error>> {
    let logo = alpha_pos_print::Gray::from_png(crate::brand::receipt_logo()).ok();
    let design = crate::config::ReceiptDesign::default();
    let change = if crate::brand::cents() { alpha_pos_core::Money(250) } else { alpha_pos_core::Money::from_sum(4_000) };
    let methods = crate::brand::payment_methods().unwrap_or_default();
    let ctx = crate::receipts::Context { design: &design, methods: &methods, logo: logo.as_ref(), change: Some(change), member: false };
    let doc = crate::receipts::receipt(&crate::receipts::sample_order(), &ctx);
    let bitmap = alpha_pos_print::render(&doc, &alpha_pos_print::RenderOptions { width_dots: 576, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 });
    let path = format!("{dir}/receipt-576.png");
    std::fs::write(&path, bitmap.to_png())?;
    println!("{path}");
    Ok(())
}

/// With a brand pack: what it is and what was wrong with it, next to the
/// pictures (brand-pack-report.txt) and on the console.
fn pack_report(dir: &str) -> Result<(), Box<dyn std::error::Error>> {
    let b = crate::brand::get();
    if b.pack.is_none() && b.problems.is_empty() {
        return Ok(());
    }
    let mut report = format!("{}\n\n", b.describe());
    if b.problems.is_empty() {
        report.push_str("No problems found.\n");
    } else {
        report.push_str(&format!("{} problem(s):\n", b.problems.len()));
        for p in &b.problems {
            report.push_str(&format!("- {p}\n"));
            eprintln!("{p}");
        }
    }
    let path = format!("{dir}/brand-pack-report.txt");
    std::fs::write(&path, report)?;
    println!("{path}");
    Ok(())
}

pub fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}
