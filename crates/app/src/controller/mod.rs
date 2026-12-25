//! The app's brain on the UI thread. It owns the till connection, the
//! signed-in cashier, the menu and the ticket, answers every callback from
//! the screens and turns state back into the screens' models.
//!
//! One module per job; this file holds what they share:
//!   login    till connection, staff picker, PIN, session
//!   ticket   the menu and the order being built
//!   payment  the pay sheet: tenders, change, discounts, safe retries
//!   member   Smart Coin members, gifts and the QR scanner
//!   orders   the orders board and live order events
//!   shift    shift totals, drawer pay-outs and closing with a blind count
//!   settings looks, layout, till connection, language
//!   printers the printers of this PC and the receipt designer
//!   calls    the operator phones: callers, their card and their orders
//!   kitchen  the kitchen screen (the cook queue)
//!   display  the customer display on a second monitor
//!   details  dish notes, the customer, the delivery address
//!   updates  checking for, downloading and installing new versions
//!   reports  the owner's Telegram sales bot
//!   history  a customer's usual dishes and last order
//!   diagnostics  Settings → Status: everything checked in one go
//!   printing receipts, kitchen tickets and the online-order print queue
//!   engine   a main till's own till server: started, watched, the start-up
//!            screen; main till or terminal
//!   wizard   the first-run wizard (main till or terminal, install code)
//!   server   Settings → Till server: the server's control center

use crate::errors::Say;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use alpha_pos_api::{ApiError, Till, live};
use alpha_pos_core::model::{Category, MemberLookup, OrderType, PaymentMethod, Product, Staff, User};
use alpha_pos_core::scan::BurstDetector;
use alpha_pos_core::tender::{CASH, Checkout, TenderLine};
use alpha_pos_core::ticket::Ticket;
use slint::{ComponentHandle, Model, Timer, TimerMode, VecModel};

use crate::config::Settings;
use crate::i18n::tr;
use crate::menu::Menu;
use crate::theme::hex;
use crate::{AppWindow, CategoryData, LineData, Login, Nav, OrderRow, Payment, ProductData, Screen, Session, StaffData, Toast};

/// Wires a screen callback to an `App` method without keeping the App alive:
/// `on!(app, global, on_pick, |app, id| app.pick(id))`.
macro_rules! on {
    ($app:expr, $global:expr, $setter:ident, |$a:ident $(, $arg:ident)*| $body:expr) => {{
        let weak = ::std::rc::Rc::downgrade($app);
        $global.$setter(move |$($arg),*| {
            if let Some($a) = weak.upgrade() {
                $body
            }
        });
    }};
}

mod calls;
mod details;
mod diagnostics;
mod display;
mod engine;
mod history;
mod kitchen;
mod login;
mod map;
mod member;
mod orders;
mod payment;
mod printers;
mod printing;
mod reports;
mod server;
mod settings;
mod shift;
mod split;
mod ticket;
mod updates;
mod wizard;

thread_local! {
    /// The running app, for events that arrive from other threads.
    static CURRENT: RefCell<std::rc::Weak<App>> = const { RefCell::new(std::rc::Weak::new()) };
}

/// Runs `f` with the app, on the UI thread (live events, link events).
fn with_app(f: impl FnOnce(&Rc<App>)) {
    if let Some(app) = CURRENT.with(|c| c.borrow().upgrade()) {
        f(&app);
    }
}

/// The till this PC talks to and who is signed in, for the threads that work
/// in the background (the report bot).
static TILL_NOW: std::sync::RwLock<Option<Arc<Till>>> = std::sync::RwLock::new(None);
static WHO_NOW: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

fn current_till() -> Option<Arc<Till>> {
    TILL_NOW.read().ok().and_then(|t| t.clone())
}

fn current_user() -> String {
    WHO_NOW.read().map(|w| w.clone()).unwrap_or_default()
}

fn set_current_user(name: &str) {
    if let Ok(mut w) = WHO_NOW.write() {
        *w = name.to_string();
    }
}

/// A draft set aside while an order from the board is on the ticket.
struct Parked {
    ticket: Ticket,
    member: Option<MemberLookup>,
    gifts: Vec<String>,
    /// Its tab number (1, 2, 3...).
    no: u32,
}

struct State {
    staff: Vec<Staff>,
    picked: Option<Staff>,
    pin: String,
    user: Option<User>,
    menu: Option<Menu>,
    /// The catalogue as loaded, so the menu can be rebuilt without the till.
    catalog: Option<(Vec<Category>, Vec<Product>)>,
    category: i64,
    query: String,
    ticket: Ticket,
    member: Option<MemberLookup>,
    pending_gift_codes: Vec<String>,
    /// Gift code -> the smallest order (so'm) it may go on; checked again at Pay.
    gift_minimums: std::collections::HashMap<String, i64>,
    methods: Vec<PaymentMethod>,
    burst: BurstDetector,
    search_before_burst: Option<String>,
    /// Digits typed on the member sheet.
    member_entry: String,
    fresh: Option<u64>,
    selected: Option<u64>,
    busy: bool,
    live: Option<live::LiveHandle>,
    checkout: Option<Checkout>,
    /// The idempotency key of the last pay attempt, with the lines and the
    /// percent it carried: a retry of the same reuses it, so a lost answer
    /// never charges twice.
    pay_key: Option<(String, Vec<TenderLine>, u32)>,
    /// Menu tiles that stand for a dish in sizes: the tile's id → its sizes.
    tile_groups: std::collections::HashMap<i64, Vec<i64>>,
    /// An order is being created on the till: taps wait for it.
    creating: bool,
    /// The create request's idempotency key and the order it was for: a
    /// retry of the same draft after no answer reuses it, so the till makes
    /// the order once even if the first attempt went through.
    create_key: Option<(String, String)>,
    /// A pay-time percentage discount, in hundredths (10 % = 1000).
    pay_pct: u32,
    /// A cashier typed the discount PIN for this payment.
    discount_unlocked: bool,
    /// The discount PIN being typed.
    discount_pin: String,
    discount: Option<(i64, String)>,
    /// Orders set aside while another customer is served: one tab each,
    /// the last one comes back when the order on screen is done.
    pages: Vec<Parked>,
    /// The tab number of the order on screen.
    page_no: u32,
    /// The pay sheet was opened from the orders board.
    from_board: bool,
    /// The signed-in person's PIN, salted and hashed, for this session only:
    /// closing the shift asks for it again (the till has no way to check a
    /// PIN without signing in, which would open a shift and notify).
    session_pin: Option<(String, String)>,
    /// The PIN typed, kept while "open a new shift?" waits for an answer.
    pin_waiting: Option<String>,
    /// The person picked said yes to opening a new shift.
    open_confirmed: bool,
    /// This till server has no Smart Coin (1.0.47 and older): no lookups.
    coins_off: bool,
}

pub struct App {
    ui: slint::Weak<AppWindow>,
    till: RefCell<Arc<Till>>,
    settings: RefCell<Settings>,
    s: RefCell<State>,
    categories: Rc<VecModel<CategoryData>>,
    products: Rc<VecModel<ProductData>>,
    lines: Rc<VecModel<LineData>>,
    staff_model: Rc<VecModel<StaffData>>,
    board: RefCell<orders::Board>,
    shift: RefCell<shift::ShiftState>,
    print: RefCell<printing::PrintState>,
    printer_ui: RefCell<printers::PrinterUi>,
    calls: RefCell<calls::CallsState>,
    reports: RefCell<reports::ReportsState>,
    history: RefCell<history::HistoryState>,
    diag: RefCell<diagnostics::DiagState>,
    kitchen: RefCell<kitchen::KitchenState>,
    split: RefCell<split::SplitState>,
    display: RefCell<display::DisplayState>,
    updates: RefCell<updates::UpdateState>,
    map: RefCell<map::MapState>,
    engine: RefCell<engine::EngineWatch>,
    wizard: RefCell<wizard::WizardState>,
    server: RefCell<server::ServerState>,
    board_rows: Rc<VecModel<OrderRow>>,
    /// The active board's three columns: new, preparing, ready.
    board_cols: [Rc<VecModel<OrderRow>>; 3],
    board_tick: Timer,
    board_soon: Timer,
    look_tick: Timer,
    print_tick: Timer,
    preview_soon: Timer,
    kitchen_tick: Timer,
    kitchen_clock: Timer,
    licence_tick: Timer,
    update_tick: Timer,
    kitchen_soon: Timer,
    toast_timer: Timer,
    clock: Timer,
    engine_tick: Timer,
}

impl App {
    pub fn start(ui: &AppWindow, settings: Settings) -> Rc<App> {
        crate::i18n::set_order_labels(&settings.order_labels);
        // A cafe without Smart Coin never asks the till about it.
        alpha_pos_api::set_smart_coin(crate::brand::smart_coin());
        let till = Arc::new(Till::new(&settings.server, &settings.device_id));
        let app = Rc::new(App {
            ui: ui.as_weak(),
            till: RefCell::new(till),
            settings: RefCell::new(settings),
            s: RefCell::new(State {
                staff: Vec::new(),
                picked: None,
                pin: String::new(),
                user: None,
                menu: None,
                catalog: None,
                category: 0,
                query: String::new(),
                ticket: Ticket::new(OrderType::Hall),
                member: None,
                pending_gift_codes: Vec::new(),
                gift_minimums: std::collections::HashMap::new(),
                methods: Vec::new(),
                burst: BurstDetector::default(),
                search_before_burst: None,
                member_entry: String::new(),
                fresh: None,
                selected: None,
                busy: false,
                live: None,
                checkout: None,
                pay_key: None,
                pay_pct: 0,
                creating: false,
                tile_groups: Default::default(),
                create_key: None,
                discount_unlocked: false,
                discount_pin: String::new(),
                discount: None,
                pages: Vec::new(),
                page_no: 1,
                from_board: false,
                session_pin: None,
                pin_waiting: None,
                open_confirmed: false,
                coins_off: !crate::brand::smart_coin(),
            }),
            categories: Rc::new(VecModel::default()),
            products: Rc::new(VecModel::default()),
            lines: Rc::new(VecModel::default()),
            staff_model: Rc::new(VecModel::default()),
            board: RefCell::new(orders::Board::default()),
            shift: RefCell::new(shift::ShiftState::default()),
            print: RefCell::new(printing::PrintState::default()),
            printer_ui: RefCell::new(printers::PrinterUi::default()),
            calls: RefCell::new(calls::CallsState::default()),
            reports: RefCell::new(reports::ReportsState::default()),
            history: RefCell::new(history::HistoryState::default()),
            diag: RefCell::new(diagnostics::DiagState::default()),
            kitchen: RefCell::new(kitchen::KitchenState::default()),
            split: RefCell::new(split::SplitState::default()),
            display: RefCell::new(display::DisplayState::default()),
            updates: RefCell::new(updates::UpdateState::default()),
            map: RefCell::new(map::MapState::default()),
            engine: RefCell::new(engine::EngineWatch::default()),
            wizard: RefCell::new(wizard::WizardState::default()),
            server: RefCell::new(server::ServerState::default()),
            board_rows: Rc::new(VecModel::default()),
            board_cols: [Rc::new(VecModel::default()), Rc::new(VecModel::default()), Rc::new(VecModel::default())],
            board_tick: Timer::default(),
            board_soon: Timer::default(),
            look_tick: Timer::default(),
            print_tick: Timer::default(),
            preview_soon: Timer::default(),
            kitchen_tick: Timer::default(),
            kitchen_clock: Timer::default(),
            licence_tick: Timer::default(),
            update_tick: Timer::default(),
            kitchen_soon: Timer::default(),
            toast_timer: Timer::default(),
            clock: Timer::default(),
            engine_tick: Timer::default(),
        });
        CURRENT.with(|c| *c.borrow_mut() = Rc::downgrade(&app));
        crate::worker::on_crash(|| with_app(|app| app.job_crashed()));
        app.set_till(app.till());
        app.bind(ui);
        app.tick_clock();
        let weak = Rc::downgrade(&app);
        app.clock.start(TimerMode::Repeated, Duration::from_secs(10), move || {
            if let Some(a) = weak.upgrade() {
                a.tick_clock();
            }
        });
        app.show_cafe_name();
        ui.global::<crate::OrderState>().set_coins_available(crate::brand::smart_coin());
        // A fresh install asks what this PC is; a main till starts and
        // watches its own till server (the start-up screen covers its boot).
        if app.wants_wizard() {
            app.open_wizard();
        } else {
            app.start_engine_watch();
        }
        app.check_server();
        app.apply_customer_display();
        app
    }

    /// The cafe's name: the receipt's title (Settings → Receipt), else the
    /// name this build was made for.
    fn cafe_name(&self) -> String {
        let title = self.settings.borrow().receipt.title.trim().to_string();
        if title.is_empty() { crate::brand::name().to_string() } else { title }
    }

    /// Puts the cafe's name on the top bar and the sign-in screen.
    fn show_cafe_name(&self) {
        self.ui().global::<Session>().set_tenant(self.cafe_name().into());
    }

    fn ui(&self) -> AppWindow {
        self.ui.upgrade().expect("window alive")
    }

    fn till(&self) -> Arc<Till> {
        self.till.borrow().clone()
    }

    /// Talks to `till` from now on (the screens and the background threads).
    fn set_till(&self, till: Arc<Till>) {
        if let Ok(mut t) = TILL_NOW.write() {
            *t = Some(till.clone());
        }
        *self.till.borrow_mut() = till;
    }

    fn bind(self: &Rc<Self>, ui: &AppWindow) {
        login::bind(self, ui);
        ticket::bind(self, ui);
        payment::bind(self, ui);
        member::bind(self, ui);
        orders::bind(self, ui);
        printing::bind(self, ui);
        printers::bind(self, ui);
        calls::bind(self, ui);
        kitchen::bind(self, ui);
        details::bind(self, ui);
        map::bind(self, ui);
        updates::bind(self, ui);
        reports::bind(self, ui);
        history::bind(self, ui);
        diagnostics::bind(self, ui);
        split::bind(self, ui);
        engine::bind(self, ui);
        wizard::bind(self, ui);
        server::bind(self, ui);
        ui.global::<Session>().set_kitchen_mode(self.is_kitchen());
        settings::bind(self, ui);
        shift::bind(self, ui);
        let nav = ui.global::<Nav>();
        on!(self, nav, on_go, |app, screen| app.go(screen));
        let session = ui.global::<Session>();
        on!(self, session, on_lock, |app| {
            app.ui().global::<Session>().set_menu_open(false);
            app.lock();
        });
        on!(self, session, on_close_shift, |app| {
            app.ui().global::<Session>().set_menu_open(false);
            app.go(Screen::Shift);
            app.close_ask();
        });
        on!(self, session, on_print_x, |app| {
            app.ui().global::<Session>().set_menu_open(false);
            app.print_x_report();
        });
    }

    /// Moves to a screen and freshens what it shows.
    fn go(self: &Rc<Self>, screen: Screen) {
        self.ui().global::<Nav>().set_screen(screen);
        match screen {
            Screen::Orders => self.refresh_board(),
            Screen::Shift => self.refresh_shift(),
            Screen::Kitchen => self.refresh_kitchen(),
            Screen::Settings => {
                self.render_prefs();
                self.render_printers();
                self.render_receipt_editor();
                self.render_engine_summary();
                let section = self.ui().global::<crate::Prefs>().get_section();
                if section >= server::FIRST {
                    self.server_opened(section);
                }
            }
            _ => {}
        }
    }

    pub fn toast(&self, text: &str, tone: &str) {
        if tone == "bad" {
            log::warn!("told the cashier: {text}");
        }
        let ui = self.ui();
        let t = ui.global::<Toast>();
        t.set_text(text.into());
        t.set_tone(tone.into());
        t.set_shown(true);
        let weak = self.ui.clone();
        let wait = if tone == "bad" { 4_200 } else { 2_600 };
        self.toast_timer.start(TimerMode::SingleShot, Duration::from_millis(wait), move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Toast>().set_shown(false);
            }
        });
    }

    fn tick_clock(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<Session>().set_clock(clock_now().into());
            ui.global::<Session>().set_date(today_long().into());
            self.render_display();
        }
    }

    /// Shows a till error in plain words; a dead session goes back to login.
    fn fail(&self, err: &ApiError) {
        if let ApiError::Licence { .. } = err {
            let ui = self.ui();
            let l = ui.global::<crate::Licence>();
            l.set_message(err.say().into());
            l.set_blocked(true);
            if let Some(app) = with_self(self) {
                app.watch_licence();
            }
            return;
        }
        if matches!(err, ApiError::LoggedOut(_)) && self.s.borrow().user.is_some() {
            self.toast(&tr("Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова", "Session ended — please log in again"), "bad");
            self.signed_out();
            return;
        }
        let text = match err {
            ApiError::Network(_) => tr("Kassa serveri javob bermayapti", "Сервер кассы не отвечает", "The till server does not answer").to_string(),
            other => other.say(),
        };
        self.toast(&text, "bad");
    }

    /// Whether the signed-in person may do `permission` (managers may do all).
    fn can(&self, permission: &str) -> bool {
        self.s.borrow().user.as_ref().is_some_and(|u| u.can(permission))
    }

    /// A background job crashed (it is in the log): nothing may keep
    /// waiting for its answer.
    fn job_crashed(&self) {
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        if pay.get_busy() {
            pay.set_busy(false);
            pay.set_error(tr("Xatolik yuz berdi — qayta urinib koʻring", "Произошла ошибка — попробуйте ещё раз", "Something went wrong: try again"));
        }
        self.print.borrow().claiming.set(false);
        self.s.borrow_mut().busy = false;
        ui.global::<Login>().set_loading(slint::SharedString::new());
        self.toast(&tr("Xatolik yuz berdi — qayta urinib koʻring", "Произошла ошибка — попробуйте ещё раз", "Something went wrong: try again"), "bad");
    }

    /// The settings file could not be written (a full or read-only disk).
    fn settings_not_saved(&self) {
        self.toast(
            &tr(
                "Sozlamalar saqlanmadi — disk toʻla yoki yozib boʻlmaydi (Holat sahifasiga qarang)",
                "Настройки не сохранились — диск полон или защищён (см. страницу Состояние)",
                "Settings were not saved: the disk is full or read-only (see Status)",
            ),
            "bad",
        );
    }

    /// Whether the ticket on screen is still the one a job started from.
    fn same_ticket(&self, serial: u64) -> bool {
        self.s.borrow().ticket.serial == serial
    }

    /// Settings that change the business (managers and admins).
    fn can_manage(&self) -> bool {
        self.can("settings.manage")
    }

    /// Whether `pin` is the signed-in person's PIN.
    fn pin_matches(&self, pin: &str) -> bool {
        self.s.borrow().session_pin.as_ref().is_some_and(|(salt, hash)| session_hash(salt, pin) == *hash)
    }
}

pub(crate) use orders::demo_board;

/// Today as the top bar shows it, in the cashier's language (design review).
pub(crate) fn demo_today() -> String {
    today_long()
}

/// The hall board's date and weekday, in the cashier's language (design review).
pub(crate) fn demo_board_date() -> (String, String) {
    board_date()
}

/// The dish notes' one-tap chips, in the cashier's language (design review).
pub(crate) fn demo_quick_notes() -> slint::ModelRc<slint::SharedString> {
    details::quick_notes()
}

/// A QR as the customer display draws it (design review).
pub(crate) fn demo_qr(text: &str) -> slint::Image {
    display::qr(text)
}

/// The session's PIN check: SHA-256 of a random salt and the PIN, kept in
/// memory only while the person is signed in.
fn session_hash(salt: &str, pin: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("alpha-pos-session:{salt}:{pin}")).iter().map(|b| format!("{b:02x}")).collect()
}

/// The `Rc` of the running app, from a plain `&App` (for timers).
fn with_self(_app: &App) -> Option<Rc<App>> {
    CURRENT.with(|c| c.borrow().upgrade())
}

/// Updates a model in place so unchanged tiles are not rebuilt (no flicker,
/// no lost scroll position, far less work on a weak PC).
fn sync_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// The colour a payment method is shown in everywhere.
fn method_tone(code: &str) -> slint::Color {
    hex(match code {
        CASH => 0x0E8655,
        "UZCARD" | crate::brand::CARD => 0x2F6BDB,
        "HUMO" => 0x1F9AA0,
        "PAYME" => 0x00A8C6,
        _ => 0x7A5AC8,
    })
}

/// "998901234567" -> "+998 90 123 45 67": the whole number, so the cashier
/// can read it out or call it back (the owner asked for no hidden digits).
fn mask_phone(phone: &str) -> String {
    crate::receipts::pretty_phone(phone)
}

/// Seconds since 1970 counted in the cafe's local time (Tashkent UTC+5, or
/// Istanbul UTC+3; neither has daylight saving), without a time-zone database.
fn local_secs() -> u64 {
    alpha_pos_core::time::local(alpha_pos_core::time::now()).max(0) as u64
}

/// "Payshanba, 12-noyabr" / "Четверг, 12 ноября" / "Thursday, 12 November" /
/// "Perşembe, 12 Kasım".
fn today_long() -> String {
    let (weekday, d, month, _) = today_parts();
    match crate::i18n::language().as_str() {
        "ru" | "en" | "tr" => format!("{weekday}, {d} {month}"),
        _ => format!("{weekday}, {d}-{month}"),
    }
}

/// The hall board's header, as Smart POS had it: ("25 Noyabr 2026", "CHORSHANBA").
fn board_date() -> (String, String) {
    let (weekday, d, month, year) = today_parts();
    let mut month = month.to_string();
    if let Some(first) = month.chars().next() {
        month = first.to_uppercase().collect::<String>() + &month[first.len_utf8()..];
    }
    (format!("{d} {month} {year}"), crate::i18n::upper(weekday))
}

/// (weekday, day of month, month name, year) in the cashier's language.
fn today_parts() -> (&'static str, String, &'static str, String) {
    let days = (local_secs() / 86_400) as i64;
    // 1 January 1970 was a Thursday.
    let weekday = (days + 3).rem_euclid(7) as usize; // 0 = Monday
    let date = alpha_pos_core::time::dmy(alpha_pos_core::time::now());
    let mut parts = date.split('.');
    let (d, m) = (parts.next().unwrap_or("1").trim_start_matches('0').to_string(), parts.next().and_then(|m| m.parse::<usize>().ok()).unwrap_or(1));
    let year = parts.next().unwrap_or("").trim().to_string();
    let lang = crate::i18n::language();
    const UZ_DAYS: [&str; 7] = ["Dushanba", "Seshanba", "Chorshanba", "Payshanba", "Juma", "Shanba", "Yakshanba"];
    const RU_DAYS: [&str; 7] = ["Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота", "Воскресенье"];
    const EN_DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    const UZ_MONTHS: [&str; 12] = ["yanvar", "fevral", "mart", "aprel", "may", "iyun", "iyul", "avgust", "sentabr", "oktabr", "noyabr", "dekabr"];
    const RU_MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
    const EN_MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    const TR_DAYS: [&str; 7] = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];
    const TR_MONTHS: [&str; 12] = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];
    let m = m.clamp(1, 12) - 1;
    match lang.as_str() {
        "ru" => (RU_DAYS[weekday], d, RU_MONTHS[m], year),
        "en" => (EN_DAYS[weekday], d, EN_MONTHS[m], year),
        "tr" => (TR_DAYS[weekday], d, TR_MONTHS[m], year),
        _ => (UZ_DAYS[weekday], d, UZ_MONTHS[m], year),
    }
}

fn clock_now() -> String {
    let secs = local_secs();
    format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
}
