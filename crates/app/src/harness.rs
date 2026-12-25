//! Headless end-to-end driver: the real controller and event loop against a
//! real till, with no display. A script thread taps through the screens
//! (callbacks and real key events, so the scanner path is the real one) and
//! saves screenshots.
//!
//!   ALPHA_POS_SERVER=http://127.0.0.1:18100 alpha-pos --drive <dir> <user_id> <pin>

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{EventLoopProxy, Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError};

use crate::{
    AppWindow, Calls, Details, Diag, History, Keyboard, KitchenView, Login, Member, Nav, OrderState, Orders, Payment, Prefs, Printers, ReceiptEditor, Reports,
    Screen, ShiftView, config, controller, i18n,
};

enum Ev {
    Run(Box<dyn FnOnce() + Send>),
    Quit,
}

struct Proxy(Mutex<mpsc::Sender<Ev>>);

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        let _ = self.0.lock().unwrap().send(Ev::Quit);
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Box<dyn FnOnce() + Send>) -> Result<(), slint::EventLoopError> {
        let _ = self.0.lock().unwrap().send(Ev::Run(event));
        Ok(())
    }
}

thread_local! {
    /// Windows opened after the main one (the customer display).
    static EXTRA: RefCell<Vec<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(Vec::new()) };
}

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
    used: Cell<bool>,
    start: Instant,
    tx: mpsc::Sender<Ev>,
    rx: Mutex<Option<mpsc::Receiver<Ev>>>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        if !self.used.replace(true) {
            return Ok(self.window.clone());
        }
        let extra = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        extra.set_size(PhysicalSize::new(1280u32, 800u32));
        EXTRA.with(|e| e.borrow_mut().push(extra.clone()));
        Ok(extra)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy(Mutex::new(self.tx.clone()))))
    }
    fn run_event_loop(&self) -> Result<(), PlatformError> {
        let rx = self.rx.lock().unwrap().take().ok_or_else(|| PlatformError::Other("event loop already ran".into()))?;
        loop {
            slint::platform::update_timers_and_animations();
            let wait = slint::platform::duration_until_next_timer_update().unwrap_or(Duration::from_millis(16)).min(Duration::from_millis(16));
            match rx.recv_timeout(wait) {
                Ok(Ev::Run(f)) => f(),
                Ok(Ev::Quit) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

/// Runs `f` on the UI thread and waits for its answer.
fn on_ui<T: Send + 'static>(ui: &slint::Weak<AppWindow>, f: impl FnOnce(&AppWindow) -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    let ui = ui.clone();
    slint::invoke_from_event_loop(move || {
        let app = ui.upgrade().expect("window");
        let _ = tx.send(f(&app));
    })
    .expect("event loop");
    rx.recv().expect("ui answer")
}

fn shot(ui: &slint::Weak<AppWindow>, dir: &str, name: &str) {
    let dir = dir.to_string();
    let name = name.to_string();
    // Render once so new rows exist and start their animations, then let
    // them settle before the real shot.
    on_ui(ui, |app| {
        let _ = app.window().take_snapshot();
    });
    thread::sleep(Duration::from_millis(450));
    on_ui(ui, move |app| {
        let img = app.window().take_snapshot().expect("snapshot");
        let path = format!("{dir}/{name}.png");
        crate::snapshot::save_png(&path, img.width(), img.height(), img.as_bytes()).expect("save");
        println!("  shot {path}");
    });
}

/// A screenshot of the second window (the customer display).
fn shot_extra(dir: &str, name: &str) {
    let path = format!("{dir}/{name}.png");
    let done = |path: String| {
        EXTRA.with(|e| {
            if let Some(w) = e.borrow().first() {
                let _ = w.window().take_snapshot();
            }
        });
        path
    };
    let (tx, rx) = mpsc::channel();
    let p = path.clone();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(done(p));
    })
    .expect("event loop");
    let _ = rx.recv();
    thread::sleep(Duration::from_millis(450));
    let (tx, rx) = mpsc::channel();
    slint::invoke_from_event_loop(move || {
        let saved = EXTRA.with(|e| {
            let list = e.borrow();
            let w = list.first()?;
            let img = w.window().take_snapshot().ok()?;
            crate::snapshot::save_png(&path, img.width(), img.height(), img.as_bytes()).ok()?;
            Some(path)
        });
        let _ = tx.send(saved);
    })
    .expect("event loop");
    if let Ok(Some(path)) = rx.recv() {
        println!("  shot {path}");
    }
}

fn wait_for(ui: &slint::Weak<AppWindow>, what: &str, secs: u64, test: impl Fn(&AppWindow) -> bool + Send + Sync + Clone + 'static) {
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        let t = test.clone();
        if on_ui(ui, move |app| t(app)) {
            return;
        }
        if Instant::now() > until {
            panic!("timed out waiting for {what}");
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Types like a USB scanner: every key 6 ms apart, then Enter.
fn scan(ui: &slint::Weak<AppWindow>, text: &str) {
    for ch in text.chars().chain(std::iter::once('\n')) {
        let s: slint::SharedString = ch.to_string().into();
        on_ui(ui, move |app| {
            app.window().dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
            app.window().dispatch_event(WindowEvent::KeyReleased { text: s });
        });
        thread::sleep(Duration::from_millis(6));
    }
}

/// A stand-in for the operator app on a phone: a plain WebSocket client
/// that says hello and reports calls, like the Android app does.
struct FakePhone(std::net::TcpStream);

impl FakePhone {
    fn connect(port: u16, token: &str) -> std::io::Result<FakePhone> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        write!(
            s,
            "GET /?token={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        if !head.starts_with(b"HTTP/1.1 101") {
            return Err(std::io::Error::other(String::from_utf8_lossy(&head).to_string()));
        }
        Ok(FakePhone(s))
    }

    /// One masked text frame, as clients must send.
    fn send(&mut self, text: &str) -> std::io::Result<()> {
        use std::io::Write;
        let data = text.as_bytes();
        let mask = [0x37u8, 0xFA, 0x21, 0x3D];
        let mut frame = vec![0x81u8];
        match data.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(n as u16).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.0.write_all(&frame)
    }
}

/// Sultan Tandir pays in lira (amounts a thousand times smaller than so'm)
/// and its card is CARD; the other kits pay in so'm with Uzcard.
/// (A brand pack's money with hundredths is driven like lira.)
fn lira() -> bool {
    crate::brand::cents()
}
fn card() -> &'static str {
    if lira() { crate::brand::CARD } else { "UZCARD" }
}
fn cash_keys() -> &'static [&'static str] {
    if lira() { &["5", "0", "0"] } else { &["1", "0", "0", "000"] }
}
fn overpay_keys() -> &'static [&'static str] {
    if lira() { &["9", "0", "0", "0"] } else { &["9", "0", "000"] }
}
fn expense_keys() -> &'static [&'static str] {
    if lira() { &["5", "0"] } else { &["5", "0", "000"] }
}
fn count_keys() -> &'static [&'static str] {
    if lira() { &["2", "1", "5"] } else { &["2", "1", "5", "000"] }
}
/// A customer's phone as a cashier types it (a Turkish mobile in Istanbul).
fn typed_phone() -> &'static str {
    match crate::phone::plan() {
        crate::phone::TURKEY => "0532 000 00 01",
        crate::phone::UZBEKISTAN => "90 000 00 01",
        _ => "+49 171 0000001",
    }
}

pub fn run(dir: &str, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let user: i32 = args.iter().skip_while(|a| *a != "--drive").nth(2).and_then(|s| s.parse().ok()).unwrap_or(43);
    let pin: String = args.iter().skip_while(|a| *a != "--drive").nth(3).cloned().unwrap_or_else(|| "2580".into());
    let (size, scale) = crate::snapshot::screen_args(args);

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let (tx, rx) = mpsc::channel();
    slint::platform::set_platform(Box::new(Headless { window: window.clone(), used: Cell::new(false), start: Instant::now(), tx, rx: Mutex::new(Some(rx)) }))
        .map_err(|e| format!("platform: {e:?}"))?;
    std::fs::create_dir_all(dir)?;

    let mut settings = config::Settings::load();
    settings.look = std::env::var("ALPHA_POS_LOOK").unwrap_or_else(|_| "day".into());
    // A cashier drive can test the discount PIN.
    if let Ok(pin) = std::env::var("ALPHA_POS_TEST_DISCOUNT_PIN") {
        settings.discounts.cashier_allowed = true;
        settings.discounts.set_pin(&pin);
    }
    i18n::set_language(&settings.language);
    let ui = AppWindow::new()?;
    crate::brand::dress_app(&ui);
    i18n::select_ui_language(&settings.language);
    crate::snapshot::set_screen(&window, size, scale);
    ui.global::<Nav>().set_screen(Screen::Staff);
    let _app = controller::App::start(&ui, settings);
    ui.show()?;

    let weak = ui.as_weak();
    let dir = dir.to_string();
    let script = thread::spawn(move || {
        let ui = weak;
        println!("staff list");
        wait_for(&ui, "the staff list", 10, |a| a.global::<Login>().get_staff().iter().count() > 0);
        shot(&ui, &dir, "01-staff");

        println!("pin");
        on_ui(&ui, move |a| a.global::<Login>().invoke_pick(user));
        // Without an open shift the till asks first, right at the name.
        if on_ui(&ui, |a| a.global::<Login>().get_open_shift_ask()) {
            println!("open a new shift? (asked at the name)");
            shot(&ui, &dir, "01b-open-shift-ask");
            on_ui(&ui, |a| a.global::<Login>().invoke_open_shift_yes());
        }
        on_ui(&ui, |a| {
            a.global::<Login>().invoke_digit("1".into());
            a.global::<Login>().invoke_digit("9".into());
        });
        shot(&ui, &dir, "02-pin-typing");
        on_ui(&ui, |a| a.global::<Login>().invoke_clear_pin());
        for d in "9999".chars() {
            on_ui(&ui, move |a| a.global::<Login>().invoke_digit(d.to_string().into()));
        }
        wait_for(&ui, "the wrong-PIN message", 10, |a| !a.global::<Login>().get_error().is_empty());
        shot(&ui, &dir, "03-pin-wrong");
        for d in pin.chars() {
            on_ui(&ui, move |a| a.global::<Login>().invoke_digit(d.to_string().into()));
        }
        // Without an open shift the till asks before the sign-in opens one.
        wait_for(&ui, "the sign-in", 15, |a| a.global::<Nav>().get_screen() == Screen::Order || a.global::<Login>().get_open_shift_ask());
        if on_ui(&ui, |a| a.global::<Login>().get_open_shift_ask()) {
            println!("open a new shift?");
            shot(&ui, &dir, "03b-open-shift-ask");
            on_ui(&ui, |a| a.global::<Login>().invoke_open_shift_yes());
        }
        println!("menu");
        wait_for(&ui, "the order screen", 15, |a| a.global::<Nav>().get_screen() == Screen::Order);
        // A shift left open from an earlier day is held up at sign-in.
        thread::sleep(Duration::from_millis(500));
        if on_ui(&ui, |a| a.global::<ShiftView>().get_stale_open()) {
            println!("  a shift from an earlier day is still open: shown, then kept for the drive");
            shot(&ui, &dir, "04-stale-shift");
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_stale_continue());
        }
        shot(&ui, &dir, "04-order-empty");

        println!("a virtual printer, set up like a manager would");
        on_ui(&ui, |a| {
            a.global::<Nav>().invoke_go(Screen::Settings);
            a.global::<Prefs>().invoke_pick_section(2);
        });
        shot(&ui, &dir, "04a-printers-empty");
        on_ui(&ui, |a| a.global::<Printers>().invoke_add());
        thread::sleep(Duration::from_millis(600));
        shot(&ui, &dir, "04b-printer-where");
        on_ui(&ui, |a| a.global::<Printers>().invoke_use_virtual());
        shot(&ui, &dir, "04c-printer-model");
        on_ui(&ui, |a| {
            let p = a.global::<Printers>();
            p.invoke_set_step(2);
            p.set_kitchen(true);
        });
        shot(&ui, &dir, "04d-printer-jobs");
        on_ui(&ui, |a| a.global::<Printers>().invoke_save());
        shot(&ui, &dir, "04e-printers");
        on_ui(&ui, |a| a.global::<Prefs>().invoke_pick_section(3));
        thread::sleep(Duration::from_millis(400));
        shot(&ui, &dir, "04f-receipt-designer");
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Order));

        println!("taps");
        let first_ids: Vec<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_products().iter().take(4).map(|p| p.id).collect());
        for (i, id) in first_ids.iter().enumerate() {
            for _ in 0..=(i % 2) {
                let id = *id;
                on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
            }
        }
        let cats: Vec<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_categories().iter().map(|c| c.id).collect());
        if let Some(drinks) = cats.get(1) {
            let drinks = *drinks;
            on_ui(&ui, move |a| a.global::<OrderState>().invoke_pick_category(drinks));
            let drink: Option<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_products().iter().next().map(|p| p.id));
            if let Some(d) = drink {
                on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(d));
            }
        }
        shot(&ui, &dir, "05-order-ticket");

        // Order tabs: a second customer while the first decides, then back.
        println!("order tabs");
        let tabs = |a: &AppWindow| a.global::<OrderState>().get_pages().iter().map(|p| format!("{}{}", p.label, if p.active { "*" } else { "" })).collect::<Vec<_>>().join(" | ");
        on_ui(&ui, |a| a.global::<OrderState>().invoke_new_page());
        thread::sleep(Duration::from_millis(300));
        println!("  after +: [{}], lines {}", on_ui(&ui, tabs), on_ui(&ui, |a| a.global::<OrderState>().get_lines().row_count()));
        if let Some(id) = first_ids.first().copied() {
            on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
        }
        thread::sleep(Duration::from_millis(300));
        shot(&ui, &dir, "05a-second-customer");
        println!("  second order: [{}]", on_ui(&ui, tabs));
        on_ui(&ui, |a| a.global::<OrderState>().invoke_open_page(1));
        thread::sleep(Duration::from_millis(300));
        shot(&ui, &dir, "05b-back-to-first");
        println!("  back on 1: [{}], lines {}", on_ui(&ui, tabs), on_ui(&ui, |a| a.global::<OrderState>().get_lines().row_count()));
        on_ui(&ui, |a| a.global::<OrderState>().invoke_open_page(2));
        thread::sleep(Duration::from_millis(300));
        // The second customer leaves: clearing their order brings the first back.
        on_ui(&ui, |a| a.global::<OrderState>().invoke_clear());
        thread::sleep(Duration::from_millis(300));
        shot(&ui, &dir, "05c-first-again");
        println!("  after clearing 2: [{}], lines {}", on_ui(&ui, tabs), on_ui(&ui, |a| a.global::<OrderState>().get_lines().row_count()));

        on_ui(&ui, |a| a.global::<OrderState>().invoke_open_details());
        let key: Option<i32> = on_ui(&ui, |a| a.global::<Details>().get_lines().row_data(0).map(|l| l.key));
        if let Some(k) = key {
            on_ui(&ui, move |a| {
                let d = a.global::<Details>();
                d.invoke_pick_line(k);
                d.invoke_quick_note(0);
                d.invoke_quick_note(1);
                d.set_comment("Hammasi bitta paketda".into());
            });
        }
        shot(&ui, &dir, "05b-details");
        on_ui(&ui, |a| a.global::<Details>().invoke_save());
        shot(&ui, &dir, "05c-ticket-notes");

        println!("search in Cyrillic");
        on_ui(&ui, |a| {
            a.global::<OrderState>().set_search("бургер".into());
            a.global::<OrderState>().invoke_search_edited("бургер".into());
        });
        shot(&ui, &dir, "06-search-cyrillic");
        on_ui(&ui, |a| {
            a.global::<OrderState>().set_search("".into());
            a.global::<OrderState>().invoke_search_edited("".into());
        });

        println!("the on-screen keyboard types into the focused field");
        on_ui(&ui, move |a| {
            // The middle of the search field: under the 60px top bar and the
            // 10px padding, 46px tall, all of it times the screen's zoom.
            let d = a.global::<crate::Theme>().get_density();
            let at = slint::LogicalPosition::new(400.0, (60.0 + 10.0 + 23.0) * d);
            let button = slint::platform::PointerEventButton::Left;
            a.window().dispatch_event(WindowEvent::PointerPressed { position: at, button });
            a.window().dispatch_event(WindowEvent::PointerReleased { position: at, button });
        });
        thread::sleep(Duration::from_millis(300));
        let was_up: bool = on_ui(&ui, |a| a.global::<Keyboard>().get_up());
        println!("  the keyboard came up for the search: {was_up}");
        for k in ["б", "у", "р"] {
            on_ui(&ui, move |a| {
                a.global::<Keyboard>().set_layout(1);
                a.global::<Keyboard>().invoke_key(k.into());
            });
            thread::sleep(Duration::from_millis(80));
        }
        shot(&ui, &dir, "06b-keyboard");
        // A sheet opening takes the focus from the search: the keyboard goes
        // (Pay tapped while searching must not leave it over the sheet).
        if crate::brand::smart_coin() {
            on_ui(&ui, |a| a.global::<OrderState>().invoke_member_open());
        } else {
            on_ui(&ui, |a| a.global::<OrderState>().invoke_open_details());
        }
        thread::sleep(Duration::from_millis(400));
        let up: bool = on_ui(&ui, |a| a.global::<Keyboard>().get_up());
        println!("  the keyboard after a sheet opened: {}", if up { "STILL UP" } else { "gone" });
        shot(&ui, &dir, "06c-sheet-over-keyboard");
        if crate::brand::smart_coin() {
            on_ui(&ui, |a| a.global::<Member>().invoke_close());
        } else {
            on_ui(&ui, |a| a.global::<Details>().invoke_close());
        }
        on_ui(&ui, |a| a.global::<Keyboard>().set_hidden(true));
        on_ui(&ui, |a| {
            a.global::<OrderState>().set_search("".into());
            a.global::<OrderState>().invoke_search_edited("".into());
        });

        if crate::brand::smart_coin() {
            println!("scanner: phone typed by a scanner on a Russian layout is not a code; a member phone is");
            scan(&ui, "901234567");
            thread::sleep(Duration::from_millis(1500));
            shot(&ui, &dir, "07-member-scanned");
            on_ui(&ui, |a| a.global::<OrderState>().invoke_member_open());
            shot(&ui, &dir, "07b-member-card");
            on_ui(&ui, |a| a.global::<Member>().invoke_close());
        } else {
            println!("scanner: no Smart Coin here, so a scanned code is only an unknown code");
            scan(&ui, "SC12345678901");
            thread::sleep(Duration::from_millis(800));
            shot(&ui, &dir, "07-code-scanned");
        }

        println!("pay: the order is created on the till, then the sheet opens");
        on_ui(&ui, |a| a.global::<OrderState>().invoke_pay());
        wait_for(&ui, "the payment sheet", 15, |a| a.global::<Payment>().get_open());
        shot(&ui, &dir, "08-pay-sheet");
        println!("card cannot overpay");
        on_ui(&ui, |a| {
            let p = a.global::<Payment>();
            p.invoke_pick_method(card().into());
            for k in overpay_keys().iter().copied() {
                p.invoke_key(k.into());
            }
        });
        shot(&ui, &dir, "09-pay-card-overpay");

        println!("discount: who may give one, the PIN for a cashier, then 10 % off");
        let mode: String = on_ui(&ui, |a| a.global::<Payment>().get_discount_mode().to_string());
        println!("  discount mode: {mode}");
        if mode == "pin" {
            on_ui(&ui, |a| a.global::<Payment>().invoke_ask_pin());
            for k in ["1", "1", "1", "1"] {
                on_ui(&ui, move |a| a.global::<Payment>().invoke_pin_key(k.into()));
            }
            let wrong: bool = on_ui(&ui, |a| a.global::<Payment>().get_pin_wrong());
            shot(&ui, &dir, "09b-discount-pin-wrong");
            let pin = std::env::var("ALPHA_POS_TEST_DISCOUNT_PIN").unwrap_or_default();
            for k in pin.chars() {
                let k = k.to_string();
                on_ui(&ui, move |a| a.global::<Payment>().invoke_pin_key(k.into()));
            }
            let after: String = on_ui(&ui, |a| a.global::<Payment>().get_discount_mode().to_string());
            println!("  a wrong PIN is refused: {wrong}; after the right PIN: {after}");
        }
        let before: String = on_ui(&ui, |a| a.global::<Payment>().get_total().to_string());
        on_ui(&ui, |a| a.global::<Payment>().invoke_set_percent("10".into()));
        let (after, cut): (String, String) =
            on_ui(&ui, |a| (a.global::<Payment>().get_total().to_string(), a.global::<Payment>().get_percent_amount().to_string()));
        println!("  10 %: {before} → {after} ({cut})");
        shot(&ui, &dir, "09c-pay-discount");
        println!("cash {} with change", cash_keys().concat());
        on_ui(&ui, |a| {
            let p = a.global::<Payment>();
            p.invoke_pick_method("CASH".into());
            for k in cash_keys().iter().copied() {
                p.invoke_key(k.into());
            }
        });
        shot(&ui, &dir, "10-pay-cash-change");
        on_ui(&ui, |a| a.global::<Payment>().invoke_confirm());
        wait_for(&ui, "the paid screen", 20, |a| a.global::<Payment>().get_done() || !a.global::<Payment>().get_error().is_empty());
        let err: String = on_ui(&ui, |a| a.global::<Payment>().get_error().to_string());
        if !err.is_empty() {
            println!("  payment error: {err}");
        }
        shot(&ui, &dir, "11-paid");
        thread::sleep(Duration::from_millis(1500));
        let folder = config::dir().join("virtual-printer");
        let mut printed: Vec<String> =
            std::fs::read_dir(&folder).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        printed.sort();
        println!("  printed: {printed:?}");
        on_ui(&ui, |a| a.global::<Payment>().invoke_new_order());

        for (mode, what) in [(1, "split evenly: guest 1 cash with change, guest 2 by card"), (2, "split by dishes: two portions of one dish, one each")] {
            println!("{what}");
            let ids: Vec<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_products().iter().take(2).map(|p| p.id).collect());
            for id in ids.iter().take(if mode == 2 { 1 } else { 2 }) {
                let id = *id;
                on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
                on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
            }
            on_ui(&ui, |a| a.global::<OrderState>().invoke_pay());
            wait_for(&ui, "the payment sheet", 15, |a| a.global::<Payment>().get_open());
            on_ui(&ui, move |a| a.global::<Payment>().invoke_set_split_mode(mode));
            if mode == 2 {
                // The second portion of the first line goes to guest 2.
                on_ui(&ui, |a| {
                    let p = a.global::<Payment>();
                    p.invoke_pick_guest(1);
                    if let Some(line) = p.get_lines().row_data(0) {
                        p.invoke_assign_unit(line.key, 1);
                    }
                    p.invoke_pick_guest(0);
                });
            }
            let shares: Vec<String> = on_ui(&ui, |a| a.global::<Payment>().get_guests().iter().map(|g| g.share.to_string()).collect());
            println!("  shares: {shares:?} (total {})", on_ui(&ui, |a| a.global::<Payment>().get_total().to_string()));
            // Guest 1: cash, 100 000 handed over (or exact when the share is more).
            on_ui(&ui, |a| {
                let p = a.global::<Payment>();
                p.invoke_pick_method("CASH".into());
                for k in cash_keys().iter().copied() {
                    p.invoke_key(k.into());
                }
            });
            shot(&ui, &dir, &format!("10{}-split-{}", if mode == 1 { "b" } else { "c" }, if mode == 1 { "even" } else { "dishes" }));
            on_ui(&ui, |a| a.global::<Payment>().invoke_guest_paid());
            // Guest 2: by card, exactly the share.
            on_ui(&ui, |a| a.global::<Payment>().invoke_pick_method(card().into()));
            on_ui(&ui, |a| a.global::<Payment>().invoke_guest_paid());
            let (all, change, err): (bool, String, String) = on_ui(&ui, |a| {
                let p = a.global::<Payment>();
                (p.get_all_paid(), p.get_split_change().to_string(), p.get_error().to_string())
            });
            println!("  all paid: {all}; change {change:?}; {err}");
            shot(&ui, &dir, &format!("10{}-split-{}-paid", if mode == 1 { "b" } else { "c" }, if mode == 1 { "even" } else { "dishes" }));
            on_ui(&ui, |a| a.global::<Payment>().invoke_confirm());
            wait_for(&ui, "the paid screen", 20, |a| a.global::<Payment>().get_done() || !a.global::<Payment>().get_error().is_empty());
            let err: String = on_ui(&ui, |a| a.global::<Payment>().get_error().to_string());
            println!("  paid: {} {err}", on_ui(&ui, |a| a.global::<Payment>().get_done()));
            on_ui(&ui, |a| a.global::<Payment>().invoke_new_order());
        }

        println!("a second order, a delivery, straight to the kitchen");
        let first: Option<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_products().iter().next().map(|p| p.id));
        if let Some(id) = first {
            on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
        }
        on_ui(&ui, |a| {
            a.global::<OrderState>().invoke_pick_order_type(2);
            a.global::<OrderState>().invoke_open_details();
            let d = a.global::<Details>();
            d.set_phone(typed_phone().into());
            d.set_address("Chilonzor 9-kvartal, 12-uy, 45-xonadon".into());
            d.set_name("Aziz".into());
            d.invoke_save();
        });
        on_ui(&ui, |a| a.global::<OrderState>().invoke_hold());
        thread::sleep(Duration::from_millis(1800));
        shot(&ui, &dir, "12-sent");

        println!("a returning customer: the phone brings their name and address");
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Order));
        on_ui(&ui, |a| a.global::<OrderState>().invoke_clear());
        let first: Option<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_products().iter().next().map(|p| p.id));
        if let Some(id) = first {
            on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
        }
        on_ui(&ui, |a| {
            a.global::<OrderState>().invoke_pick_order_type(2);
            a.global::<OrderState>().invoke_open_details();
            let d = a.global::<Details>();
            d.set_phone(typed_phone().into());
            d.invoke_phone_edited(typed_phone().into());
        });
        wait_for(&ui, "the customer lookup", 10, |a| !a.global::<Details>().get_found_note().is_empty());
        let (name, note, addresses): (String, String, Vec<String>) = on_ui(&ui, |a| {
            let d = a.global::<Details>();
            (d.get_name().to_string(), d.get_found_note().to_string(), d.get_past_addresses().iter().map(|s| s.to_string()).collect())
        });
        println!("  name {name:?}; {note}; earlier addresses {addresses:?}");
        on_ui(&ui, |a| a.global::<Details>().invoke_use_address(0));
        shot(&ui, &dir, "12a-returning-customer");
        on_ui(&ui, |a| a.global::<Details>().invoke_close());
        on_ui(&ui, |a| a.global::<OrderState>().invoke_clear());

        if crate::brand::smart_coin() {
            println!("the member sheet: typed phone");
            on_ui(&ui, |a| a.global::<OrderState>().invoke_member_type_code());
            for k in ["9", "0", "1", "2", "3", "4", "5", "6", "7"] {
                on_ui(&ui, move |a| a.global::<Member>().invoke_key(k.into()));
            }
            shot(&ui, &dir, "12b-member-find");
            on_ui(&ui, |a| a.global::<Member>().invoke_find());
            wait_for(&ui, "the member card", 15, |a| a.global::<Member>().get_view() == 1 || !a.global::<Member>().get_error().is_empty());
            shot(&ui, &dir, "12c-member-card");
            on_ui(&ui, |a| {
                a.global::<Member>().invoke_detach();
            });
        }

        println!("the orders board");
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Orders));
        wait_for(&ui, "the board rows", 15, |a| a.global::<Orders>().get_rows().iter().count() > 0);
        shot(&ui, &dir, "13-orders");
        let first: Option<i32> = on_ui(&ui, |a| a.global::<Orders>().get_rows().iter().next().map(|r| r.id));
        if let Some(id) = first {
            on_ui(&ui, move |a| a.global::<Orders>().invoke_select(id));
            wait_for(&ui, "the order detail", 10, |a| a.global::<Orders>().get_has_detail());
            thread::sleep(Duration::from_millis(600));
            shot(&ui, &dir, "14-order-detail");
            on_ui(&ui, |a| a.global::<Orders>().invoke_cancel_ask());
            on_ui(&ui, |a| a.global::<Orders>().invoke_cancel_pick(1));
            shot(&ui, &dir, "15-cancel-sheet");
            on_ui(&ui, |a| a.global::<Orders>().invoke_cancel_close());
            on_ui(&ui, |a| a.global::<Orders>().invoke_courier_ask());
            wait_for(&ui, "the couriers", 10, |a| !a.global::<Orders>().get_couriers_loading());
            shot(&ui, &dir, "15b-couriers");
            on_ui(&ui, |a| a.global::<Orders>().invoke_courier_close());
        }
        on_ui(&ui, |a| a.global::<Orders>().invoke_pick_filter(3));
        shot(&ui, &dir, "16-orders-all");

        println!("settings");
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Settings));
        shot(&ui, &dir, "17-settings-look");
        on_ui(&ui, |a| {
            a.global::<Prefs>().invoke_pick_look("night".into());
            a.global::<Prefs>().invoke_pick_accent(2);
        });
        shot(&ui, &dir, "18-settings-night-blue");
        on_ui(&ui, |a| {
            a.global::<Prefs>().invoke_pick_look("day".into());
            a.global::<Prefs>().invoke_pick_accent(-1);
            a.global::<Prefs>().invoke_pick_section(1);
        });
        shot(&ui, &dir, "19-settings-menu");
        on_ui(&ui, |a| a.global::<Prefs>().invoke_pick_section(5));
        shot(&ui, &dir, "20-settings-till");
        on_ui(&ui, |a| a.global::<Prefs>().invoke_pick_section(4));
        shot(&ui, &dir, "21-settings-screens");
        on_ui(&ui, |a| {
            a.global::<Prefs>().invoke_pick_section(9);
            a.global::<Diag>().invoke_run();
        });
        wait_for(&ui, "the status checks", 15, |a| !a.global::<Diag>().get_busy());
        shot(&ui, &dir, "21z-status");
        if let Ok(url) = std::env::var("ALPHA_POS_TEST_UPDATE_URL") {
            on_ui(&ui, move |a| {
                let p = a.global::<Prefs>();
                p.invoke_pick_section(7);
                p.invoke_set_update_url(url.into());
                p.invoke_check_update();
            });
            wait_for(&ui, "the update check", 10, |a| {
                let s = a.global::<Prefs>().get_update_state();
                s != "checking" && !s.is_empty()
            });
            shot(&ui, &dir, "21a-update");
        }
        if let Ok(fake) = std::env::var("ALPHA_POS_TEST_TELEGRAM_DIR") {
            println!("the owner's Telegram reports (a fake Telegram on loopback)");
            on_ui(&ui, |a| {
                a.global::<Prefs>().invoke_pick_section(8);
                a.global::<Reports>().invoke_connect("123456789:TESTTOKEN_abcdefghijklmnopqrstuvwxyz".into());
            });
            wait_for(&ui, "the bot to run", 15, |a| a.global::<Reports>().get_state() == "running");
            on_ui(&ui, |a| a.global::<Reports>().invoke_pair());
            shot(&ui, &dir, "21b-reports-pairing");
            let link: String = on_ui(&ui, |a| a.global::<Reports>().get_pairing_link().to_string());
            let secret = link.split("start=").nth(1).unwrap_or("").to_string();
            let update = |n: u32, text: &str| {
                let body = format!(
                    r#"{{"update_id": {n}, "message": {{"message_id": {n}, "chat": {{"id": 777, "type": "private"}}, "from": {{"id": 777, "first_name": "Ega", "last_name": "Smart"}}, "text": "{text}"}}}}"#
                );
                let _ = std::fs::write(format!("{fake}/queue/{n:03}.json"), body);
            };
            update(1, &format!("/start {secret}"));
            wait_for(&ui, "the owner to pair", 20, |a| !a.global::<Reports>().get_owner().is_empty());
            update(2, "/today");
            update(3, "/cashiers");
            thread::sleep(Duration::from_millis(4000));
            shot(&ui, &dir, "21c-reports-owner");
            let sent = std::fs::read_to_string(format!("{fake}/sent.log")).unwrap_or_default();
            for line in sent.lines() {
                let first = line.split("\\n").next().unwrap_or(line);
                println!("  telegram got: {}", first.chars().take(140).collect::<String>());
            }
        }

        println!("an operator phone rings");
        on_ui(&ui, |a| {
            a.global::<Nav>().invoke_go(Screen::Order);
            a.global::<Calls>().invoke_toggle(true);
        });
        thread::sleep(Duration::from_millis(800));
        let token = alpha_pos_link::LinkSettings::load_or_create(&config::dir()).map(|l| l.token).unwrap_or_default();
        match FakePhone::connect(alpha_pos_link::DEFAULT_PORT, &token) {
            Ok(mut phone) => {
                let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
                let _ = phone.send(r#"{"type":"operator_hello","protocol":3,"role":"operator","app":"Smart POS Operator 2.2"}"#);
                let _ = phone.send(&format!(
                    r#"{{"type":"call_state","calls":[{{"id":"c-1","phone":"+998901234567","direction":"in","state":"ringing","since":{since}}}]}}"#
                ));
                wait_for(&ui, "the caller popup", 10, |a| a.global::<Calls>().get_caller_open());
                wait_for(&ui, "the caller's history", 10, |a| a.global::<History>().get_known());
                thread::sleep(Duration::from_millis(800));
                shot(&ui, &dir, "21b-caller");
                let _ = phone.send(&format!(
                    r#"{{"type":"call_state","calls":[{{"id":"c-1","phone":"+998901234567","direction":"in","state":"active","since":{since}}}]}}"#
                ));
                thread::sleep(Duration::from_millis(500));
                on_ui(&ui, |a| {
                    if a.global::<History>().get_can_repeat() {
                        a.global::<History>().invoke_repeat_last();
                    } else {
                        a.global::<Calls>().invoke_caller_new_order();
                    }
                });
                shot(&ui, &dir, "21c-caller-new-order");
                on_ui(&ui, |a| a.global::<Calls>().invoke_open_panel());
                shot(&ui, &dir, "21d-calls-panel");
                on_ui(&ui, |a| {
                    a.global::<Calls>().invoke_close_panel();
                    a.global::<Calls>().invoke_open_qr();
                });
                shot(&ui, &dir, "21e-pairing-qr");
                on_ui(&ui, |a| {
                    a.global::<Calls>().invoke_close_qr();
                    a.global::<OrderState>().invoke_clear();
                });
            }
            Err(e) => println!("  the fake phone could not connect: {e}"),
        }

        println!("the shift");
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Shift));
        wait_for(&ui, "the shift", 15, |a| a.global::<ShiftView>().get_open());
        shot(&ui, &dir, "22-shift");
        on_ui(&ui, |a| {
            let v = a.global::<ShiftView>();
            v.invoke_expense_ask();
            for k in expense_keys().iter().copied() {
                v.invoke_expense_key(k.into());
            }
            v.invoke_expense_pick(0);
            v.set_expense_comment("Non (sinov)".into());
        });
        on_ui(&ui, |a| {
            let v = a.global::<ShiftView>();
            v.set_expense_to_query("Ra".into());
            v.invoke_expense_to_search("Ra".into());
        });
        wait_for(&ui, "the recipients", 10, |a| a.global::<ShiftView>().get_expense_to_found().row_count() > 0);
        on_ui(&ui, |a| a.global::<ShiftView>().invoke_expense_to_pick(0));
        shot(&ui, &dir, "23-shift-expense");
        on_ui(&ui, |a| a.global::<ShiftView>().invoke_expense_save());
        wait_for(&ui, "the expense to save", 15, |a| !a.global::<ShiftView>().get_expense_open() || !a.global::<ShiftView>().get_expense_error().is_empty());
        let err: String = on_ui(&ui, |a| a.global::<ShiftView>().get_expense_error().to_string());
        if !err.is_empty() {
            println!("  expense error: {err}");
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_expense_close());
        }
        thread::sleep(Duration::from_millis(1200));
        shot(&ui, &dir, "24-shift-after-expense");
        println!("an X report");
        on_ui(&ui, |a| a.global::<ShiftView>().invoke_print_x());
        wait_for(&ui, "the X report", 30, |a| !a.global::<ShiftView>().get_printing());
        thread::sleep(Duration::from_millis(1500));
        shot(&ui, &dir, "24b-shift-x-report");

        println!("closing: check");
        on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_ask());
        wait_for(&ui, "the check", 30, |a| {
            let v = a.global::<ShiftView>();
            v.get_unpaid() >= 0 || !v.get_close_error().is_empty()
        });
        shot(&ui, &dir, "25a-close-check");
        let mut unpaid: i32 = on_ui(&ui, |a| a.global::<ShiftView>().get_unpaid());
        if unpaid > 0 {
            // As a cashier would: the unpaid orders on the board, cancelled.
            // Only this drive's cashier's (other people use the sandbox too).
            println!("  {unpaid} unpaid orders keep the shift open: cancelling this cashier's test orders");
            let me: String = on_ui(&ui, |a| a.global::<crate::Session>().get_staff_name().to_string());
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_show_unpaid());
            wait_for(&ui, "the unpaid orders", 15, |a| a.global::<Orders>().get_rows().iter().count() > 0);
            thread::sleep(Duration::from_millis(800));
            let ids: Vec<i32> = on_ui(&ui, |a| a.global::<Orders>().get_rows().iter().filter(|r| !r.paid).map(|r| r.id).collect());
            let mut cancelled = 0;
            for id in ids.into_iter().take(40) {
                on_ui(&ui, move |a| a.global::<Orders>().invoke_select(id));
                wait_for(&ui, "the order detail", 10, move |a| a.global::<Orders>().get_has_detail() && a.global::<Orders>().get_detail().id == id);
                let who: String = on_ui(&ui, |a| a.global::<Orders>().get_detail().cashier.to_string());
                if who.trim() != me.trim() {
                    continue;
                }
                on_ui(&ui, |a| {
                    let o = a.global::<Orders>();
                    o.invoke_cancel_ask();
                    o.invoke_cancel_pick(0);
                    o.invoke_cancel_confirm();
                });
                thread::sleep(Duration::from_millis(1200));
                cancelled += 1;
            }
            println!("  cancelled {cancelled} of {me}'s unpaid test orders");
            on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Shift));
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_ask());
            wait_for(&ui, "the check again", 30, |a| {
                let v = a.global::<ShiftView>();
                v.get_unpaid() >= 0 || !v.get_close_error().is_empty()
            });
            unpaid = on_ui(&ui, |a| a.global::<ShiftView>().get_unpaid());
            shot(&ui, &dir, "25a2-close-check-again");
        }
        if unpaid != 0 {
            println!("  {unpaid} unpaid orders still keep the shift open (as the till would)");
        } else {
            println!("closing: blind count");
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_next());
            on_ui(&ui, |a| {
                let v = a.global::<ShiftView>();
                for k in count_keys().iter().copied() {
                    v.invoke_count_key(k.into());
                }
            });
            shot(&ui, &dir, "25b-close-count");
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_next());
            wait_for(&ui, "the confirm step", 20, |a| {
                let v = a.global::<ShiftView>();
                !v.get_busy() && (v.get_close_step() == 2 || !v.get_close_error().is_empty())
            });
            shot(&ui, &dir, "25c-close-confirm");
            if on_ui(&ui, |a| a.global::<ShiftView>().get_mismatch()) {
                println!("  the cash does not match: counting again, the same");
                on_ui(&ui, |a| a.global::<ShiftView>().invoke_count_again());
                on_ui(&ui, |a| {
                    let v = a.global::<ShiftView>();
                    for k in count_keys().iter().copied() {
                        v.invoke_count_key(k.into());
                    }
                });
                shot(&ui, &dir, "25d-close-recount");
                on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_next());
                wait_for(&ui, "the confirm step again", 20, |a| {
                    let v = a.global::<ShiftView>();
                    !v.get_busy() && v.get_close_step() == 2
                });
                if on_ui(&ui, |a| a.global::<ShiftView>().get_mismatch()) {
                    // Still off: count again once more is not offered; a note is needed.
                    on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_next());
                    let asked: bool = on_ui(&ui, |a| !a.global::<ShiftView>().get_close_error().is_empty() && !a.global::<ShiftView>().get_confirm_open());
                    println!("  a note is required for a difference: {asked}");
                    on_ui(&ui, |a| a.global::<ShiftView>().set_close_note("Sinov: farq tekshiruvi".into()));
                }
                shot(&ui, &dir, "25e-close-difference");
            }
            println!("closing: the PIN");
            on_ui(&ui, |a| a.global::<ShiftView>().invoke_close_next());
            wait_for(&ui, "the PIN confirmation", 5, |a| a.global::<ShiftView>().get_confirm_open());
            for d in "0000".chars() {
                on_ui(&ui, move |a| a.global::<ShiftView>().invoke_confirm_key(d.to_string().into()));
            }
            let wrong: String = on_ui(&ui, |a| a.global::<ShiftView>().get_confirm_error().to_string());
            println!("  a wrong PIN: {wrong}");
            shot(&ui, &dir, "25f-close-pin-wrong");
            let pin2 = pin.clone();
            for d in pin2.chars() {
                on_ui(&ui, move |a| a.global::<ShiftView>().invoke_confirm_key(d.to_string().into()));
            }
            wait_for(&ui, "the close answer", 30, |a| {
                let v = a.global::<ShiftView>();
                !v.get_busy() && (v.get_close_step() == 3 || !v.get_close_error().is_empty())
            });
            thread::sleep(Duration::from_millis(2500));
            shot(&ui, &dir, "26-shift-closed");
            let (step, err): (i32, String) = on_ui(&ui, |a| (a.global::<ShiftView>().get_close_step(), a.global::<ShiftView>().get_close_error().to_string()));
            println!("  closed: {} {err}", step == 3);
            if step == 3 {
                // As a cashier: sign out, and the next sign-in asks to open a new shift.
                println!("sign out, then a new shift");
                on_ui(&ui, |a| a.global::<ShiftView>().invoke_finish());
                wait_for(&ui, "the staff list", 15, |a| a.global::<Nav>().get_screen() == Screen::Staff && a.global::<Login>().get_staff().iter().count() > 0);
                on_ui(&ui, move |a| a.global::<Login>().invoke_pick(user));
                let asked: bool = on_ui(&ui, |a| a.global::<Login>().get_open_shift_ask());
                println!("  asked to open a new shift: {asked}");
                shot(&ui, &dir, "26b-open-shift-again");
                on_ui(&ui, |a| a.global::<Login>().invoke_open_shift_yes());
                let pin3 = pin.clone();
                for d in pin3.chars() {
                    on_ui(&ui, move |a| a.global::<Login>().invoke_digit(d.to_string().into()));
                }
                wait_for(&ui, "the order screen again", 15, |a| a.global::<Nav>().get_screen() == Screen::Order);
                thread::sleep(Duration::from_millis(600));
                shot(&ui, &dir, "26c-new-shift-opened");
            }
        }
        on_ui(&ui, |a| a.global::<ShiftView>().set_close_open(false));

        println!("the kitchen screen");
        on_ui(&ui, |a| a.global::<Prefs>().invoke_set_device_role(1));
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Kitchen));
        wait_for(&ui, "the kitchen queue", 15, |a| {
            let k = a.global::<KitchenView>();
            k.get_tickets().row_count() > 0 || !k.get_problem().is_empty()
        });
        shot(&ui, &dir, "27-kitchen");
        // Big screens: a grid, pages, dish totals, and keys from a bump bar.
        let (per_page, count, totals): (i32, usize, Vec<String>) = on_ui(&ui, |a| {
            let k = a.global::<KitchenView>();
            (k.get_page_size(), k.get_tickets().row_count(), k.get_totals().iter().take(4).map(|d| format!("{}×{}", d.qty, d.name)).collect())
        });
        println!("  {count} tickets, {per_page} a page; to cook: {totals:?}");
        let turned: bool = on_ui(&ui, |a| a.global::<KitchenView>().invoke_key(slint::SharedString::from(slint::platform::Key::RightArrow)));
        let page: i32 = on_ui(&ui, |a| a.global::<KitchenView>().get_page());
        println!("  right arrow turned the page: {turned} (page {})", page + 1);
        shot(&ui, &dir, "27b-kitchen-page-2");
        on_ui(&ui, |a| {
            a.global::<KitchenView>().invoke_key(slint::SharedString::from(slint::platform::Key::Home));
        });
        let before: usize = on_ui(&ui, |a| a.global::<KitchenView>().get_tickets().row_count());
        let bumped: bool = on_ui(&ui, |a| a.global::<KitchenView>().invoke_key("1".into()));
        let after: usize = on_ui(&ui, |a| a.global::<KitchenView>().get_tickets().row_count());
        println!("  key 1 marked the first ticket ready: {bumped} ({before} → {after} tickets)");
        let first: Option<(i32, i32)> = on_ui(&ui, |a| {
            let t = a.global::<KitchenView>().get_tickets().row_data(0)?;
            Some((t.id, t.items.row_data(0)?.id))
        });
        if let Some((order, item)) = first {
            on_ui(&ui, move |a| a.global::<KitchenView>().invoke_item_tap(order, item));
            shot(&ui, &dir, "28-kitchen-tap");
            on_ui(&ui, move |a| a.global::<KitchenView>().invoke_bump(order));
            thread::sleep(Duration::from_millis(1500));
            shot(&ui, &dir, "29-kitchen-bump");

            println!("the Ready tab: the bumped order, and back to cooking");
            on_ui(&ui, |a| a.global::<KitchenView>().invoke_refresh());
            wait_for(&ui, "the bumped order on the Ready tab", 15, move |a| a.global::<KitchenView>().get_ready().iter().any(|t| t.id == order));
            on_ui(&ui, |a| a.global::<KitchenView>().set_tab(1));
            let (count, reopen) = on_ui(&ui, move |a| {
                let ready = a.global::<KitchenView>().get_ready();
                let mine = ready.iter().find(|t| t.id == order);
                (ready.row_count(), mine.map(|t| (t.can_reopen, t.kind_label.to_string(), t.source.to_string())))
            });
            println!("  ready orders: {count}; the bumped one (can reopen, type, source): {reopen:?}");
            shot(&ui, &dir, "29b-kitchen-ready-tab");
            if reopen.as_ref().is_some_and(|r| r.0) {
                on_ui(&ui, move |a| a.global::<KitchenView>().invoke_reopen(order));
                wait_for(&ui, "the order back in the cooking queue", 15, move |a| a.global::<KitchenView>().get_tickets().iter().any(|t| t.id == order));
                on_ui(&ui, |a| a.global::<KitchenView>().set_tab(0));
                println!("  back to cooking: yes");
                shot(&ui, &dir, "29c-kitchen-reopened");
            }
        }
        on_ui(&ui, |a| a.global::<Prefs>().invoke_set_device_role(0));

        println!("the customer display");
        on_ui(&ui, |a| {
            let r = a.global::<ReceiptEditor>();
            r.set_qr(true);
            r.set_qr_data("https://t.me/example_bot".into());
            r.invoke_changed();
            a.global::<Nav>().invoke_go(Screen::Order);
            a.global::<Prefs>().invoke_set_customer_display(1);
        });
        shot_extra(&dir, "30-display-welcome");
        let ids: Vec<i32> = on_ui(&ui, |a| a.global::<OrderState>().get_products().iter().take(3).map(|p| p.id).collect());
        for id in ids {
            on_ui(&ui, move |a| a.global::<OrderState>().invoke_add_product(id));
        }
        shot_extra(&dir, "31-display-order");
        on_ui(&ui, |a| a.global::<OrderState>().invoke_pay());
        wait_for(&ui, "the payment sheet", 15, |a| a.global::<Payment>().get_open());
        on_ui(&ui, |a| a.global::<Payment>().invoke_confirm());
        wait_for(&ui, "the paid screen", 20, |a| a.global::<Payment>().get_done());
        shot_extra(&dir, "32-display-paid");
        on_ui(&ui, |a| {
            a.global::<Payment>().invoke_new_order();
            a.global::<Prefs>().invoke_set_customer_display(2);
        });
        thread::sleep(Duration::from_millis(1500));
        shot_extra(&dir, "33-display-queue");
        // An order becomes ready at the till: the hall board announces it.
        on_ui(&ui, |a| a.global::<Nav>().invoke_go(Screen::Orders));
        wait_for(&ui, "the board", 10, |a| a.global::<Orders>().get_rows().row_count() > 0);
        let ready: Option<i32> = on_ui(&ui, |a| a.global::<Orders>().get_rows().iter().find(|r| r.paid && r.status == "preparing").map(|r| r.id));
        if let Some(id) = ready {
            on_ui(&ui, move |a| a.global::<Orders>().invoke_select(id));
            wait_for(&ui, "the detail", 10, |a| a.global::<Orders>().get_primary() == "ready");
            on_ui(&ui, |a| a.global::<Orders>().invoke_primary_action());
            thread::sleep(Duration::from_millis(2000));
            shot_extra(&dir, "34-display-ready");
        }
        on_ui(&ui, |a| a.global::<Prefs>().invoke_set_customer_display(0));

        on_ui(&ui, |_| slint::quit_event_loop().ok());
    });
    ui.run()?;
    script.join().map_err(|_| "the script failed")?;
    Ok(())
}

/// `--drive-server <dir> <user> <pin> main|terminal`: the first-run wizard,
/// a main till's start-up and Settings → Server control, against
/// tools/fake-engine.py (tools/drive-server.sh sets the scene: a fresh
/// settings folder, the fake engine as ALPHA_POS_ENGINE_EXE, discovery on
/// loopback only). `main` sets this PC up as a main till with an install
/// code, signs in as a manager and goes through every Server section, a
/// restart that fails once and a restore behind its typed word and PIN;
/// `terminal` sets up a terminal that finds that main till on the network.
pub fn run_server(dir: &str, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let rest: Vec<String> = args.iter().skip_while(|a| *a != "--drive-server").skip(2).cloned().collect();
    let user: i32 = rest.first().and_then(|s| s.parse().ok()).unwrap_or(43);
    let pin: String = rest.get(1).cloned().unwrap_or_else(|| "1234".into());
    let terminal = rest.get(2).is_some_and(|m| m == "terminal");
    let (size, scale) = crate::snapshot::screen_args(args);

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let (tx, rx) = mpsc::channel();
    slint::platform::set_platform(Box::new(Headless { window: window.clone(), used: Cell::new(false), start: Instant::now(), tx, rx: Mutex::new(Some(rx)) }))
        .map_err(|e| format!("platform: {e:?}"))?;
    std::fs::create_dir_all(dir)?;

    let mut settings = config::Settings::load();
    settings.look = std::env::var("ALPHA_POS_LOOK").unwrap_or_else(|_| "day".into());
    if let Ok(lang) = std::env::var("ALPHA_POS_LANG") {
        settings.language = lang;
    }
    // Nothing leaves this PC: no look at the cafe's real update channel.
    settings.update_url.clear();
    i18n::set_language(&settings.language);
    let ui = AppWindow::new()?;
    crate::brand::dress_app(&ui);
    i18n::select_ui_language(&settings.language);
    crate::snapshot::set_screen(&window, size, scale);
    ui.global::<Nav>().set_screen(Screen::Staff);
    let _app = controller::App::start(&ui, settings);
    ui.show()?;

    let weak = ui.as_weak();
    let dir = dir.to_string();
    let script = thread::spawn(move || {
        let ui = weak;
        // A step that fails ends the run (and the window) instead of leaving it open.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if terminal {
                drive_terminal(&ui, &dir, user, &pin);
            } else {
                drive_main(&ui, &dir, user, &pin);
            }
        }));
        on_ui(&ui, |_| slint::quit_event_loop().ok());
        if let Err(e) = outcome {
            std::panic::resume_unwind(e);
        }
    });
    ui.run()?;
    script.join().map_err(|_| "the script failed")?;
    Ok(())
}

/// The fake engine's control API, for what a test sets up behind the till.
fn fake_engine(method: &str, args: serde_json::Value) {
    match crate::engine::control().map(|c| c.call(method, args)) {
        Some(Ok(_)) => {}
        Some(Err(e)) => println!("  fake engine {method}: {e}"),
        None => println!("  fake engine {method}: no control token"),
    }
}

fn sign_in(ui: &slint::Weak<AppWindow>, dir: &str, user: i32, pin: &str, shot_name: &str) {
    wait_for(ui, "the staff list", 30, |a| a.global::<Login>().get_staff().iter().count() > 0 && !a.global::<crate::Engine>().get_startup());
    if !shot_name.is_empty() {
        shot(ui, dir, shot_name);
    }
    on_ui(ui, move |a| a.global::<Login>().invoke_pick(user));
    if on_ui(ui, |a| a.global::<Login>().get_open_shift_ask()) {
        on_ui(ui, |a| a.global::<Login>().invoke_open_shift_yes());
    }
    for d in pin.chars() {
        on_ui(ui, move |a| a.global::<Login>().invoke_digit(d.to_string().into()));
    }
    wait_for(ui, "the sign-in", 20, |a| a.global::<Nav>().get_screen() == Screen::Order || a.global::<Login>().get_open_shift_ask());
    if on_ui(ui, |a| a.global::<Login>().get_open_shift_ask()) {
        on_ui(ui, |a| a.global::<Login>().invoke_open_shift_yes());
    }
    wait_for(ui, "the order screen", 20, |a| a.global::<Nav>().get_screen() == Screen::Order);
    thread::sleep(Duration::from_millis(500));
    if on_ui(ui, |a| a.global::<ShiftView>().get_stale_open()) {
        on_ui(ui, |a| a.global::<ShiftView>().invoke_stale_continue());
    }
}

/// Opens a Server section and waits until its page has what it asked for.
fn server_section(ui: &slint::Weak<AppWindow>, section: i32) {
    on_ui(ui, move |a| a.global::<Prefs>().invoke_pick_section(section));
    thread::sleep(Duration::from_millis(300));
    wait_for(ui, "the server's answer", 20, |a| a.global::<crate::ServerPanel>().get_busy().is_empty());
    thread::sleep(Duration::from_millis(500));
}

fn toast_text(ui: &slint::Weak<AppWindow>) -> String {
    on_ui(ui, |a| a.global::<crate::Toast>().get_text().to_string())
}

fn drive_main(ui: &slint::Weak<AppWindow>, dir: &str, user: i32, pin: &str) {
    use crate::{Engine, ServerPanel, Wizard};
    println!("first-run wizard: main till or terminal");
    wait_for(ui, "the wizard", 10, |a| a.global::<Wizard>().get_open());
    shot(ui, dir, "01-wizard-role");
    on_ui(ui, |a| a.global::<Wizard>().invoke_pick_main());
    thread::sleep(Duration::from_millis(600));
    shot(ui, dir, "02-wizard-code");
    println!("a code typed wrong");
    on_ui(ui, |a| {
        a.global::<Wizard>().set_code("K7QD-2MHX".into());
        a.global::<Wizard>().invoke_apply_code("K7QD-2MHX".into());
    });
    shot(ui, dir, "03-wizard-code-wrong");
    println!("the install code (the engine redeems it, then restarts)");
    on_ui(ui, |a| {
        a.global::<Wizard>().set_code("k7qd 2mhx 9tpa".into());
        a.global::<Wizard>().invoke_apply_code("k7qd 2mhx 9tpa".into());
    });
    thread::sleep(Duration::from_millis(150));
    shot(ui, dir, "04-wizard-applying");
    wait_for(ui, "the code applied", 120, |a| a.global::<Wizard>().get_step() == 3 || !a.global::<Wizard>().get_error().is_empty());
    let error = on_ui(ui, |a| a.global::<Wizard>().get_error().to_string());
    println!("  done: {}", if error.is_empty() { "yes" } else { &error });
    shot(ui, dir, "05-wizard-done");
    on_ui(ui, |a| a.global::<Wizard>().invoke_finish());

    println!("the start-up screen while the till server boots");
    let mut seen = std::collections::BTreeSet::new();
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        let (up, step) = on_ui(ui, |a| (a.global::<Engine>().get_startup(), a.global::<Engine>().get_step()));
        if !up && seen.len() > 1 {
            break;
        }
        if up && seen.insert(step) {
            let name = match step {
                1 => "06-startup-database",
                2 => "07-startup-migrating",
                3 => "08-startup-server",
                _ => "06-startup-starting",
            };
            shot(ui, dir, name);
        }
        thread::sleep(Duration::from_millis(250));
    }
    println!("  phases shown: {seen:?}");
    sign_in(ui, dir, user, pin, "09-staff-after-startup");

    println!("Settings → Server control");
    on_ui(ui, |a| {
        a.global::<Nav>().invoke_go(Screen::Settings);
        a.global::<Prefs>().invoke_pick_section(5);
    });
    thread::sleep(Duration::from_millis(500));
    shot(ui, dir, "10-till-connection-main");
    for (section, name) in [
        (20, "11-server-status"),
        (21, "12-server-cloud"),
        (22, "13-server-licence"),
        (23, "14-server-backups"),
        (24, "15-server-updates"),
        (25, "16-server-support"),
        (26, "17-server-logs"),
        (27, "18-server-fiscal"),
        (28, "19-server-audit"),
        (29, "20-server-advanced"),
    ] {
        server_section(ui, section);
        shot(ui, dir, name);
    }

    println!("cloud sync: sync now");
    server_section(ui, 21);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_sync_now());
    wait_for(ui, "the sync", 20, |a| a.global::<ServerPanel>().get_busy().is_empty());
    println!("  {}", toast_text(ui));
    shot(ui, dir, "21-cloud-synced");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_resend_failed());
    wait_for(ui, "the resend", 20, |a| a.global::<ServerPanel>().get_busy().is_empty());
    println!("  resend: {}", toast_text(ui));

    println!("licence: the plans");
    server_section(ui, 22);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_load_plans());
    wait_for(ui, "the plans", 20, |a| a.global::<ServerPanel>().get_plans().row_count() > 0);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_pick_plan(1));
    shot(ui, dir, "22-licence-plans");

    println!("updates: the server's check");
    server_section(ui, 24);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_check_engine_update());
    wait_for(ui, "the update check", 20, |a| a.global::<ServerPanel>().get_busy().is_empty());
    thread::sleep(Duration::from_millis(400));
    shot(ui, dir, "23-updates-available");

    println!("support: switched on");
    server_section(ui, 25);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_set_tunnel(true));
    thread::sleep(Duration::from_millis(3500));
    server_section(ui, 25);
    shot(ui, dir, "24-support-on");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_set_tunnel(false));

    println!("logs: one line opened");
    server_section(ui, 26);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_pick_log(2));
    thread::sleep(Duration::from_millis(300));
    shot(ui, dir, "25-logs-line");

    println!("owner audit bot: token, chat, on");
    server_section(ui, 28);
    on_ui(ui, |a| {
        let p = a.global::<ServerPanel>();
        p.invoke_save_audit_token("123456:ABCdefGhIJ-test".into());
    });
    wait_for(ui, "the save", 10, |a| a.global::<ServerPanel>().get_busy().is_empty());
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_save_audit_chats("-1001234567890".into()));
    wait_for(ui, "the save", 10, |a| a.global::<ServerPanel>().get_busy().is_empty());
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_set_audit("enabled".into(), true));
    wait_for(ui, "the save", 10, |a| a.global::<ServerPanel>().get_busy().is_empty());
    thread::sleep(Duration::from_millis(300));
    shot(ui, dir, "26-audit-ready");

    println!("advanced: the settings, one changed, the admin sign-in");
    server_section(ui, 29);
    wait_for(ui, "the settings", 20, |a| a.global::<ServerPanel>().get_config().row_count() > 0);
    on_ui(ui, |a| {
        let p = a.global::<ServerPanel>();
        p.invoke_edit_config("FISCAL_TIN".into(), "301234567".into());
        p.invoke_show_admin();
    });
    thread::sleep(Duration::from_millis(600));
    shot(ui, dir, "27-advanced-changed");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_save_config());
    wait_for(ui, "the save", 10, |a| a.global::<ServerPanel>().get_busy().is_empty());
    println!("  saved: {}", toast_text(ui));

    println!("a restart that fails once, then «Try again»");
    fake_engine("fake_fail_next", serde_json::json!(["migrating"]));
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_restart_engine());
    thread::sleep(Duration::from_millis(300));
    shot(ui, dir, "28-restart-ask");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_ask_answer(true));
    wait_for(ui, "the start-up screen", 20, |a| a.global::<Engine>().get_startup());
    shot(ui, dir, "29-restarting");
    wait_for(ui, "the failure", 40, |a| a.global::<Engine>().get_failed());
    shot(ui, dir, "30-startup-failed");
    on_ui(ui, |a| a.global::<Engine>().invoke_show_details());
    thread::sleep(Duration::from_millis(1200));
    shot(ui, dir, "31-startup-details");
    on_ui(ui, |a| a.global::<Engine>().invoke_retry());
    wait_for(ui, "the server back", 60, |a| !a.global::<Engine>().get_startup());
    thread::sleep(Duration::from_millis(500));
    shot(ui, dir, "32-back-after-retry");

    println!("a restore: the typed word, then the manager's PIN");
    server_section(ui, 23);
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_backup_now());
    wait_for(ui, "the backup", 30, |a| a.global::<ServerPanel>().get_busy().is_empty());
    thread::sleep(Duration::from_millis(800));
    shot(ui, dir, "33-backup-made");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_restore(0));
    thread::sleep(Duration::from_millis(300));
    on_ui(ui, |a| {
        a.global::<Keyboard>().set_hidden(false);
        a.global::<Keyboard>().set_focused(true);
    });
    shot(ui, dir, "34-restore-word");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_typed("restore".into()));
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_confirm());
    for d in "9999".chars() {
        on_ui(ui, move |a| a.global::<ServerPanel>().invoke_danger_digit(d.to_string().into()));
    }
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_confirm());
    thread::sleep(Duration::from_millis(300));
    shot(ui, dir, "35-restore-wrong-pin");
    for d in pin.chars() {
        on_ui(ui, move |a| a.global::<ServerPanel>().invoke_danger_digit(d.to_string().into()));
    }
    shot(ui, dir, "36-restore-pin");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_confirm());
    wait_for(ui, "the restore", 60, |a| a.global::<ServerPanel>().get_busy().is_empty() && !a.global::<ServerPanel>().get_danger_open());
    thread::sleep(Duration::from_millis(800));
    println!("  {}", toast_text(ui));
    shot(ui, dir, "37-restored-signed-out");

    println!("delete everything, then set the till up again by hand (its licence)");
    sign_in(ui, dir, user, pin, "");
    on_ui(ui, |a| {
        a.global::<Nav>().invoke_go(Screen::Settings);
        a.global::<Prefs>().invoke_pick_section(29);
    });
    wait_for(ui, "the settings", 20, |a| a.global::<ServerPanel>().get_busy().is_empty());
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_factory_reset());
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_typed("reset".into()));
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_confirm());
    for d in pin.chars() {
        on_ui(ui, move |a| a.global::<ServerPanel>().invoke_danger_digit(d.to_string().into()));
    }
    shot(ui, dir, "38-reset-pin");
    on_ui(ui, |a| a.global::<ServerPanel>().invoke_danger_confirm());
    wait_for(ui, "the wizard again", 60, |a| a.global::<Wizard>().get_open() && a.global::<Wizard>().get_step() == 1);
    thread::sleep(Duration::from_millis(500));
    shot(ui, dir, "39-wizard-again");
    on_ui(ui, |a| a.global::<Wizard>().invoke_by_hand());
    wait_for(ui, "the licence step", 60, |a| a.global::<Wizard>().get_step() == 4 || a.global::<Wizard>().get_step() == 3);
    thread::sleep(Duration::from_millis(300));
    shot(ui, dir, "40-wizard-licence");
    if on_ui(ui, |a| a.global::<Wizard>().get_step()) == 4 {
        on_ui(ui, |a| {
            a.global::<Wizard>().invoke_pick_plan(1);
            a.global::<Wizard>().invoke_register("owner@example.com".into());
        });
        wait_for(ui, "the registration", 60, |a| a.global::<Wizard>().get_step() == 3 || !a.global::<Wizard>().get_error().is_empty());
        shot(ui, dir, "41-wizard-registered");
    }
    on_ui(ui, |a| a.global::<Wizard>().invoke_finish());
    sign_in(ui, dir, user, pin, "42-staff-after-reset");
}

fn drive_terminal(ui: &slint::Weak<AppWindow>, dir: &str, user: i32, pin: &str) {
    use crate::{Engine, Wizard};
    println!("first-run wizard on a terminal");
    wait_for(ui, "the wizard", 10, |a| a.global::<Wizard>().get_open());
    on_ui(ui, |a| a.global::<Wizard>().invoke_pick_terminal());
    thread::sleep(Duration::from_millis(200));
    shot(ui, dir, "51-wizard-searching");
    wait_for(ui, "the search", 20, |a| !a.global::<Wizard>().get_searching());
    shot(ui, dir, "52-wizard-found");
    let found = on_ui(ui, |a| a.global::<Wizard>().get_found().row_count());
    println!("  tills found: {found}");
    if found > 0 {
        on_ui(ui, |a| a.global::<Wizard>().invoke_use_found(0));
    } else {
        on_ui(ui, |a| a.global::<Wizard>().invoke_use_address("127.0.0.1:18100".into()));
    }
    wait_for(ui, "the terminal set up", 20, |a| a.global::<Wizard>().get_step() == 3 || !a.global::<Wizard>().get_error().is_empty());
    shot(ui, dir, "53-wizard-terminal-done");
    on_ui(ui, |a| a.global::<Wizard>().invoke_finish());
    sign_in(ui, dir, user, pin, "54-terminal-staff");
    println!("Settings on a terminal");
    on_ui(ui, |a| {
        a.global::<Nav>().invoke_go(Screen::Settings);
        a.global::<Prefs>().invoke_pick_section(5);
        a.global::<Engine>().invoke_search();
    });
    wait_for(ui, "the search", 20, |a| !a.global::<Engine>().get_searching());
    thread::sleep(Duration::from_millis(300));
    shot(ui, dir, "55-till-connection-terminal");
    on_ui(ui, |a| a.global::<Prefs>().invoke_pick_section(20));
    thread::sleep(Duration::from_millis(400));
    shot(ui, dir, "56-server-on-terminal");
}
