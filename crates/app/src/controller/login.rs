//! The till connection, the staff picker, the PIN pad and the session.

use crate::errors::Say;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use alpha_pos_api::{ApiError, Till, live};
use alpha_pos_core::model::{Role, Shift, Staff, User};
use alpha_pos_core::time;
use slint::{ComponentHandle, ModelRc, SharedString, Timer};

use super::App;
use crate::config::Settings;
use crate::i18n::tr;
use crate::menu::{Menu, initials};
use crate::theme::hex;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Login, Nav, Screen, Session, ShiftView, StaffData};

const STAFF_TONES: [u32; 8] = [0x2F6BDB, 0x0E8655, 0xC0508A, 0xE0782B, 0x7A5AC8, 0x1F9AA0, 0xB86E00, 0xD23B3B];

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let login = ui.global::<Login>();
    login.set_staff(ModelRc::from(app.staff_model.clone()));
    login.set_version(format!("v{}", env!("CARGO_PKG_VERSION")).into());
    login.set_pin_max(app.settings.borrow().pin_length as i32);
    login.set_server(app.settings.borrow().server.trim_start_matches("http://").into());

    on!(app, login, on_pick, |app, id| app.pick(id as i64));
    on!(app, login, on_digit, |app, d| app.digit(&d));
    on!(app, login, on_backspace, |app| app.backspace());
    on!(app, login, on_clear_pin, |app| app.clear_pin());
    on!(app, login, on_submit, |app| app.submit());
    on!(app, login, on_back, |app| app.back());
    on!(app, login, on_connect, |app, text| app.connect(&text));
    on!(app, login, on_open_connect, |app| app.open_connect());
    on!(app, login, on_reload_staff, |app| app.check_server());
    on!(app, login, on_open_shift_yes, |app| app.open_shift_yes());
    on!(app, login, on_open_shift_no, |app| app.open_shift_no());
    let licence = ui.global::<crate::Licence>();
    on!(app, licence, on_recheck, |app| app.check_licence(true));
}

impl App {
    pub(super) fn check_server(self: &Rc<Self>) {
        let ui = self.ui();
        let login = ui.global::<Login>();
        login.set_server_state("checking".into());
        login.set_server_error("".into());
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.health().and_then(|_| till.staff()),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let login = ui.global::<Login>();
                match res {
                    Ok(staff) => {
                        login.set_server_state("ok".into());
                        app.set_staff(staff);
                        app.check_licence(false);
                        if ui.global::<Nav>().get_screen() == Screen::Connect {
                            ui.global::<Nav>().set_screen(Screen::Staff);
                        }
                    }
                    Err(e) => {
                        login.set_server_state("fail".into());
                        login.set_server_error(e.say().into());
                        // An unregistered or lapsed licence refuses even the staff
                        // list: the licence screen says so (and, on a main till,
                        // offers to set it up) instead of "does not answer".
                        if matches!(e, ApiError::Licence { .. }) {
                            app.fail(&e);
                        }
                    }
                }
            },
        );
    }

    /// Asks the till about its licence: a block covers the app, a coming
    /// end shows a quiet warning. `by_hand`: the cashier tapped "Check again".
    pub(super) fn check_licence(self: &Rc<Self>, by_hand: bool) {
        let ui = self.ui();
        ui.global::<crate::Licence>().set_checking(true);
        let till = self.till();
        let weak = Rc::downgrade(self);
        // The status can say "blocked" on a till that does not enforce it:
        // only a real refusal blocks the screen.
        let probe = move || -> Result<(alpha_pos_api::LicenceStatus, bool), ApiError> {
            let status = till.licence()?;
            let enforced = status.is_blocked && matches!(till.staff(), Err(ApiError::Licence { .. }));
            Ok((status, enforced))
        };
        spawn(Lane::Side, probe, move |res| {
            let Some(app) = weak.upgrade() else { return };
            let ui = app.ui();
            let l = ui.global::<crate::Licence>();
            l.set_checking(false);
            match res {
                Ok((status, true)) => {
                    log::warn!("licence: the till refuses work ({})", status.status);
                    l.set_message(status.message.unwrap_or_else(|| status.status.clone()).into());
                    l.set_blocked(true);
                    app.watch_licence();
                }
                Ok((status, false)) => {
                    let was_blocked = l.get_blocked();
                    l.set_blocked(false);
                    let warning = match status.days_remaining {
                        Some(d) if d <= 7 => {
                            format!("{} {d} {}", tr("Litsenziya", "Лицензия истекает через", "The licence ends in"), tr("kundan keyin tugaydi", "дн.", "days"))
                        }
                        _ => String::new(),
                    };
                    l.set_warning(warning.into());
                    if was_blocked || by_hand {
                        app.toast(&tr("Litsenziya faol", "Лицензия активна", "The licence is active"), "good");
                    }
                    // The staff list was refused while it was blocked.
                    if was_blocked && app.s.borrow().user.is_none() {
                        app.check_server();
                    }
                    app.licence_tick.stop();
                }
                Err(_) if by_hand => app.toast(&tr("Kassa serveri javob bermayapti", "Сервер кассы не отвечает", "The till server does not answer"), "bad"),
                Err(_) => {}
            }
        });
    }

    /// While blocked, look again every minute: a renewed licence frees the
    /// till without anyone touching it.
    pub(super) fn watch_licence(self: &Rc<Self>) {
        if self.licence_tick.running() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.licence_tick.start(slint::TimerMode::Repeated, Duration::from_secs(60), move || {
            if let Some(app) = weak.upgrade() {
                app.check_licence(false);
            }
        });
    }

    fn set_staff(&self, staff: Vec<Staff>) {
        // Who signs in here. A kitchen PC: the chefs, managers to help, and
        // cashiers last (a kitchen that still uses a cashier account, until
        // the till server lets chef accounts work the queue). A till:
        // cashiers and managers first, chefs at the end (a chef who signs in
        // on a till gets the kitchen screen).
        // Operators (call-centre staff) work on a till, never in the kitchen.
        let kitchen = self.is_kitchen();
        let mut staff: Vec<Staff> = staff
            .into_iter()
            .filter(|s| matches!(s.role, Role::Cashier | Role::Manager | Role::Chef) || (!kitchen && s.role == Role::Operator))
            .collect();
        let rank = |r: Role| match (kitchen, r) {
            (true, Role::Chef) | (false, Role::Cashier | Role::Operator) => 0,
            (_, Role::Manager) => 1,
            _ => 2,
        };
        staff.sort_by(|a, b| rank(a.role).cmp(&rank(b.role)).then(b.on_shift.cmp(&a.on_shift)).then_with(|| a.display_name().cmp(&b.display_name())));
        self.ui().global::<Login>().set_kitchen(kitchen);
        let rows: Vec<StaffData> = staff
            .iter()
            .map(|s| StaffData {
                id: s.id as i32,
                name: s.display_name().into(),
                initials: initials(&s.display_name()).into(),
                role: role_name(s.role).into(),
                on_shift: s.on_shift,
                tone: hex(STAFF_TONES[(s.id as usize) % STAFF_TONES.len()]),
            })
            .collect();
        self.staff_model.set_vec(rows);
        self.s.borrow_mut().staff = staff;
    }

    /// Points the app at another till address and checks it.
    pub(super) fn connect(self: &Rc<Self>, text: &str) {
        let Some(server) = Settings::normalize_server(text) else {
            self.ui().global::<Login>().set_server_error(tr("Manzil notoʻgʻri", "Неверный адрес", "That address is not valid"));
            return;
        };
        // Only an address where a till answers is kept: a typo (or a passer-by)
        // must not leave the till pointing nowhere.
        let till = Arc::new(Till::new(&server, &self.settings.borrow().device_id));
        let ui = self.ui();
        ui.global::<Login>().set_server_error("".into());
        ui.global::<Login>().set_server_state("checking".into());
        let weak = Rc::downgrade(self);
        let probe = till.clone();
        spawn(
            Lane::Side,
            move || probe.health(),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let login = ui.global::<Login>();
                login.set_server_state("".into());
                match res {
                    Ok(_) => {
                        log::info!("till address set to {server}");
                        {
                            let mut st = app.settings.borrow_mut();
                            st.server = server.clone();
                            st.server_role = crate::config::role_of(&server).into();
                            st.save();
                        }
                        app.render_role();
                        app.set_till(till);
                        login.set_server(server.trim_start_matches("http://").into());
                        app.check_server();
                    }
                    Err(e) => {
                        login.set_server_error(
                            format!(
                                "{} ({e})",
                                tr(
                                    "Bu manzilda Alpha POS kassasi javob bermadi",
                                    "По этому адресу касса Alpha POS не ответила",
                                    "No Alpha POS till answers at this address"
                                )
                            )
                            .into(),
                        );
                    }
                }
            },
        );
    }

    fn pick(&self, id: i64) {
        let Some(person) = self.s.borrow().staff.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let ui = self.ui();
        let login = ui.global::<Login>();
        login.set_picked(id as i32);
        login.set_picked_name(person.display_name().into());
        login.set_picked_initials(initials(&person.display_name()).into());
        login.set_picked_role(role_name(person.role).into());
        login.set_picked_tone(hex(STAFF_TONES[(id as usize) % STAFF_TONES.len()]));
        login.set_error("".into());
        login.set_pin_length(0);
        // Signing in opens a shift for a cashier, manager or operator who has
        // none: asked now, before the PIN (a mistyped PIN then never asks twice).
        let opens = matches!(person.role, Role::Cashier | Role::Manager | Role::Operator) && !person.on_shift;
        {
            let mut s = self.s.borrow_mut();
            s.picked = Some(person);
            s.pin.clear();
            s.pin_waiting = None;
            s.open_confirmed = false;
        }
        login.set_opens_shift(false);
        ui.global::<Nav>().set_screen(Screen::Pin);
        if opens {
            self.ask_open_shift(None);
        }
    }

    fn digit(self: &Rc<Self>, d: &str) {
        if self.s.borrow().busy {
            return;
        }
        let max = self.settings.borrow().pin_length.max(4) as usize;
        let len = {
            let mut s = self.s.borrow_mut();
            if s.pin.len() >= 12 {
                return;
            }
            s.pin.push_str(d);
            s.pin.len()
        };
        let ui = self.ui();
        let login = ui.global::<Login>();
        login.set_error("".into());
        login.set_pin_length(len as i32);
        if len == max {
            self.submit();
        }
    }

    fn backspace(&self) {
        let len = {
            let mut s = self.s.borrow_mut();
            s.pin.pop();
            s.pin.len()
        };
        self.ui().global::<Login>().set_pin_length(len as i32);
    }

    fn clear_pin(&self) {
        self.s.borrow_mut().pin.clear();
        let ui = self.ui();
        let login = ui.global::<Login>();
        login.set_pin_length(0);
        login.set_error("".into());
    }

    fn back(&self) {
        self.clear_pin();
        {
            let mut s = self.s.borrow_mut();
            s.open_confirmed = false;
            s.pin_waiting = None;
        }
        let ui = self.ui();
        ui.global::<Login>().set_opens_shift(false);
        ui.global::<Login>().set_open_shift_ask(false);
        ui.global::<Nav>().set_screen(Screen::Staff);
    }

    fn submit(self: &Rc<Self>) {
        let (person, pin) = {
            let mut s = self.s.borrow_mut();
            let Some(person) = s.picked.clone() else {
                return;
            };
            if s.pin.is_empty() || s.busy {
                return;
            }
            s.busy = true;
            (person, std::mem::take(&mut s.pin))
        };
        self.ui().global::<Login>().set_busy(true);
        if !matches!(person.role, Role::Cashier | Role::Manager | Role::Operator) || self.s.borrow().open_confirmed {
            self.sign_in(person.id, pin);
            return;
        }
        // The list may be old (a shift closed on another till since): the
        // till is asked again whether this sign-in opens a shift.
        let till = self.till();
        let weak = Rc::downgrade(self);
        let id = person.id;
        spawn(
            Lane::Order,
            move || till.staff().map(|list| list.iter().find(|s| s.id == id).map(|s| s.on_shift)),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let on_shift = match res {
                    Ok(Some(on)) => on,
                    _ => person.on_shift,
                };
                if on_shift {
                    app.sign_in(person.id, pin);
                } else {
                    app.ask_open_shift(Some(pin));
                }
            },
        );
    }

    /// "Open a new shift?" before the sign-in that opens it; `pin` when it
    /// was already typed (the sign-in goes on after a yes).
    fn ask_open_shift(&self, pin: Option<String>) {
        {
            let mut s = self.s.borrow_mut();
            s.busy = false;
            s.pin_waiting = pin;
        }
        let ui = self.ui();
        let login = ui.global::<Login>();
        login.set_busy(false);
        login.set_open_shift_time(format!("{} · {}", time::hm(time::now()), time::dmy(time::now())).into());
        login.set_open_shift_note(if self.is_kitchen() {
            tr(
                "Bu oshxona kompyuteri: smena va undagi pul shu kompyuterga yoziladi",
                "Это компьютер кухни: смена и деньги в ней будут записаны на него",
                "This is the kitchen PC: the shift and its money are recorded on this PC",
            )
        } else {
            SharedString::new()
        });
        login.set_open_shift_ask(true);
    }

    fn open_shift_yes(self: &Rc<Self>) {
        let Some(id) = self.s.borrow().picked.as_ref().map(|p| p.id) else {
            return;
        };
        let pin = {
            let mut s = self.s.borrow_mut();
            s.open_confirmed = true;
            s.pin_waiting.take()
        };
        let ui = self.ui();
        ui.global::<Login>().set_open_shift_ask(false);
        ui.global::<Login>().set_opens_shift(true);
        log::info!("user {id} said yes to opening a new shift");
        if let Some(pin) = pin {
            self.sign_in(id, pin);
        }
    }

    fn open_shift_no(&self) {
        self.back();
    }

    /// Signs in on the till (which opens or resumes a cashier's shift).
    fn sign_in(self: &Rc<Self>, id: i64, pin: String) {
        self.s.borrow_mut().busy = true;
        let ui = self.ui();
        ui.global::<Login>().set_busy(true);
        let till = self.till();
        let salt = crate::config::uuid_like();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || {
                let login = till.login(id, &pin)?;
                // Closing the shift asks for this PIN again; only its hash stays.
                let check = super::session_hash(&salt, &pin);
                Ok::<_, ApiError>((login, (salt, check)))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                app.s.borrow_mut().busy = false;
                let ui = app.ui();
                let login = ui.global::<Login>();
                login.set_busy(false);
                match res {
                    Ok((l, check)) => {
                        app.s.borrow_mut().session_pin = Some(check);
                        app.signed_in(l.user, l.active_shift);
                    }
                    Err(e) => {
                        login.set_pin_length(0);
                        login.set_error(login_error(&e));
                        app.shake();
                    }
                }
            },
        );
    }

    fn shake(&self) {
        let ui = self.ui();
        ui.global::<Login>().set_shake_x(14.0);
        let weak = self.ui.clone();
        Timer::single_shot(Duration::from_millis(70), move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Login>().set_shake_x(0.0);
            }
        });
    }

    fn signed_in(self: &Rc<Self>, user: User, shift: Option<Shift>) {
        let ui = self.ui();
        let name = format!("{} {}", user.first_name, user.last_name).trim().to_string();
        let session = ui.global::<Session>();
        session.set_staff_name(name.clone().into());
        session.set_staff_initials(initials(&name).into());
        session.set_staff_role(role_name(user.role).into());
        session.set_shift_open(shift.is_some());
        super::set_current_user(&name);
        log::info!("signed in: {name} ({:?}, user {})", user.role, user.id);
        if let Some(shift) = shift.as_ref() {
            self.shift_on_sign_in(shift);
        }
        self.s.borrow_mut().user = Some(user);
        // A ticket begun before this sign-in starts as this person's kind of
        // order: an operator's is always a delivery.
        let kind = self.default_order_type();
        let operator = self.is_operator();
        {
            let mut s = self.s.borrow_mut();
            if s.ticket.is_draft() && (s.ticket.is_empty() || operator) {
                s.ticket.order_type = kind;
            }
        }
        self.render_prefs();
        ui.global::<Login>().set_loading(tr("Menyu yuklanmoqda…", "Загрузка меню…", "Loading the menu…"));
        self.load_menu();
        self.listen_live();
    }

    fn load_menu(self: &Rc<Self>) {
        let till = self.till();
        let hide_free = self.settings.borrow().hide_free_products;
        // A cook never takes money: the kitchen screen needs no payment methods
        // (and the till would refuse a chef the list).
        let kitchen_only = self.s.borrow().user.as_ref().is_some_and(|u| u.role == Role::Chef);
        // A cafe with methods of its own (Sultan Tandir: cash and card) never
        // shows the till server's list.
        let own = crate::brand::payment_methods();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || -> Result<_, ApiError> {
                // Without the till's list the usual methods still work.
                let methods = match own {
                    Some(own) => Ok(own),
                    None if kitchen_only => Ok(fallback_methods()),
                    None => till.payment_methods().map_err(|e| e.to_string()),
                };
                Ok((till.categories()?, till.products()?, methods))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                ui.global::<Login>().set_loading("".into());
                match res {
                    Ok((cats, prods, methods)) => {
                        let methods = match methods {
                            Ok(m) if !m.is_empty() => m,
                            other => {
                                let why = other.err().unwrap_or_else(|| "empty list".into());
                                log::warn!("payment methods could not be read ({why}): using cash, Uzcard, Humo and Payme");
                                app.toast(
                                    &tr(
                                        "Toʻlov turlari oʻqilmadi — odatdagilari ishlatiladi",
                                        "Способы оплаты не загрузились — используются обычные",
                                        "Payment methods could not be read: the usual ones are used",
                                    ),
                                    "bad",
                                );
                                fallback_methods()
                            }
                        };
                        let menu = Menu::new(cats.clone(), prods.clone(), hide_free);
                        {
                            let mut s = app.s.borrow_mut();
                            s.catalog = Some((cats, prods));
                            s.category = menu.categories.first().map_or(crate::menu::ALL, |c| c.id);
                            s.menu = Some(menu);
                            s.methods = methods;
                        }
                        app.render_categories();
                        app.render_products();
                        app.render_ticket();
                        app.go(app.home_screen());
                    }
                    Err(e) => {
                        app.fail(&e);
                        ui.global::<Nav>().set_screen(Screen::Staff);
                    }
                }
            },
        );
    }

    /// Order events from the till's socket go to the board (and the print
    /// queue); they are hints, the board always re-reads.
    fn listen_live(self: &Rc<Self>) {
        let base = self.till().base().to_string();
        let handle = live::listen(&base, "/ws/orders/", move |event| {
            let _ = slint::invoke_from_event_loop(move || super::with_app(|app| app.on_live(event)));
        });
        self.s.borrow_mut().live = Some(handle);
        self.refresh_board();
    }

    /// Says which shift the person works in: a new one, or the one they
    /// left. A shift opened on an earlier working day is held up: it should
    /// be closed before the new day's money goes into it.
    fn shift_on_sign_in(&self, shift: &Shift) {
        let started = shift.start_time.as_deref().and_then(time::parse);
        let title = format!("{} #{}", tr("Smena", "Смена", "Shift"), shift.id);
        let since = started.map(|t| match crate::i18n::language().as_str() {
            "ru" => format!("с {} {}", time::dmy(t), time::hm(t)),
            "en" => format!("since {} {}", time::dmy(t), time::hm(t)),
            "tr" => format!("{} {} itibarıyla", time::dmy(t), time::hm(t)),
            _ => format!("{} {} dan beri", time::dmy(t), time::hm(t)),
        });
        self.ui().global::<Session>().set_shift_label([Some(title.clone()), since].into_iter().flatten().collect::<Vec<_>>().join(" · ").into());
        if shift.resumed != Some(true) {
            log::info!("shift #{} opened", shift.id);
            self.toast(&format!("{title} {}", tr("ochildi", "открыта", "opened")), "good");
            return;
        }
        let Some(started) = started else { return };
        let now = time::now();
        if started < time::day_start(now, super::shift::DAY_STARTS) {
            log::warn!("shift #{} has been open since {} {}", shift.id, time::dmy(started), time::hm(started));
            let ui = self.ui();
            let v = ui.global::<ShiftView>();
            v.set_stale_title(title.into());
            let (when, long) = (format!("{} {}", time::dmy(started), time::hm(started)), super::orders::age(time::minutes_ago(started)));
            let since = match crate::i18n::language().as_str() {
                "ru" => format!("Эта смена открыта с {when} ({long})."),
                "en" => format!("This shift has been open since {when} ({long})."),
                "tr" => format!("Bu vardiya {when} itibarıyla açık ({long})."),
                _ => format!("Bu smena {when} dan beri ochiq ({long})."),
            };
            let why = tr(
                "Yangi kun pulini unga qoʻshmaslik uchun avval uni yoping.",
                "Закройте её, чтобы деньги нового дня не попали в старую смену.",
                "Close it so the new day's money does not go into it.",
            );
            v.set_stale_text(format!("{since} {why}").into());
            v.set_stale_open(true);
        } else {
            self.toast(&format!("{title} {} {}", tr("davom etmoqda ·", "продолжается · с", "continues · since"), time::hm(started)), "good");
        }
    }

    pub(super) fn lock(self: &Rc<Self>) {
        let till = self.till();
        spawn(Lane::Order, move || till.logout(), |_| {});
        self.signed_out();
    }

    pub(super) fn signed_out(&self) {
        if let Some(u) = self.s.borrow().user.as_ref() {
            log::info!("signed out: user {}", u.id);
        }
        self.clear_queue_board();
        // Call windows close; the phones stay connected for the next cashier.
        self.close_call_windows();
        {
            let mut s = self.s.borrow_mut();
            s.user = None;
            s.pin.clear();
            s.live = None;
            s.session_pin = None;
            s.pin_waiting = None;
            s.open_confirmed = false;
        }
        super::set_current_user("");
        self.ui().global::<Session>().set_menu_open(false);
        self.ui().global::<Session>().set_shift_label("".into());
        let ui = self.ui();
        ui.global::<Login>().set_pin_length(0);
        ui.global::<Login>().set_open_shift_ask(false);
        ui.global::<ShiftView>().set_stale_open(false);
        ui.global::<Nav>().set_screen(Screen::Staff);
        self.render_prefs();
        // Who is on shift may have changed (a shift was just closed).
        if let Some(app) = super::with_self(self) {
            app.check_server();
        }
    }
}

/// Why a sign-in failed, in the cashier's language.
fn login_error(e: &ApiError) -> SharedString {
    let message = match e {
        ApiError::Refused { message, .. } => message.to_lowercase(),
        _ => String::new(),
    };
    if matches!(e, ApiError::LoggedOut(_)) || matches!(e.status(), Some(401 | 422)) {
        tr("PIN notoʻgʻri", "Неверный PIN", "Wrong PIN")
    } else if message.contains("not bound to this terminal") {
        tr(
            "Bu kassirning smenasi boshqa kassada ochiq — avval oʻsha yerda yoping",
            "Смена этого кассира открыта на другой кассе — сначала закройте её там",
            "This cashier's shift is open on another till: close it there first",
        )
    } else if e.status() == Some(429) || message.contains("too many") {
        tr(
            "Juda koʻp urinish — bir daqiqadan keyin qayta urinib koʻring",
            "Слишком много попыток — попробуйте через минуту",
            "Too many tries: try again in a minute",
        )
    } else if ["inactive", "suspend", "blocked", "disabled", "deactivat"].iter().any(|w| message.contains(w)) {
        tr("Bu xodim bloklangan — menejerga murojaat qiling", "Этот сотрудник заблокирован — обратитесь к менеджеру", "This person is blocked: ask a manager")
    } else if matches!(e, ApiError::Network(_)) {
        tr("Kassa serveri javob bermayapti", "Сервер кассы не отвечает", "The till server does not answer")
    } else if matches!(e, ApiError::Decode(_)) {
        tr("Kassa serveridan tushunarsiz javob keldi", "Непонятный ответ сервера кассы", "The till server gave an answer that makes no sense")
    } else {
        SharedString::from(e.say())
    }
}

pub(super) fn role_name(role: Role) -> String {
    match role {
        Role::Manager => tr("Menejer", "Менеджер", "Manager"),
        Role::Chef => tr("Oshpaz", "Повар", "Chef"),
        Role::Admin => tr("Administrator", "Администратор", "Admin"),
        Role::Operator => tr("Operator", "Оператор", "Operator"),
        _ => tr("Kassir", "Кассир", "Cashier"),
    }
    .to_string()
}

/// Cash, Uzcard, Humo and Payme: what every till takes, for when the till's
/// own list cannot be read.
fn fallback_methods() -> Vec<alpha_pos_core::model::PaymentMethod> {
    [("CASH", "Naqd"), ("UZCARD", "Uzcard"), ("HUMO", "Humo"), ("PAYME", "Payme")]
        .iter()
        .enumerate()
        .map(|(i, (code, label))| alpha_pos_core::model::PaymentMethod {
            code: (*code).into(),
            label: (*label).into(),
            color: None,
            sort_order: i as i64,
            is_active: true,
        })
        .collect()
}
