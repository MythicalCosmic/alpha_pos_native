//! Operator phones: the cafe's Android phones (the operator app) report
//! their calls over the LAN (`alpha_pos_link`). A new caller pops up with
//! their Smart Coin card and open orders, and one tap starts their order with
//! the phone on it, so their coins are credited.
//!
//! When something pops up follows the old till: only with someone signed
//! in, only for phones in the operator role; a waiting call, or a caller who
//! rings while an order is being entered, gets a quiet banner instead.

use std::path::PathBuf;
use std::rc::Rc;

use alpha_pos_core::model::{MemberLookup, OrderStatus};
use alpha_pos_core::time;
use alpha_pos_link::{Call, CallChange, CallState, Direction, LinkConfig, LinkEvent, LinkHandle, LinkSettings, Role};
use alpha_pos_print::{Doc, RenderOptions};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use super::orders::{status_key, status_label};
use super::{App, member::member_card};
use crate::config;
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, CallRow, CallerOrder, Calls, Details, Keyboard, MapView, Member, Nav, OrderState, Payment, Screen, Session};

/// Ended calls stay in "Recently" this long (the phones keep ten minutes).
const RECENT_MS: u64 = 10 * 60 * 1000;

#[derive(Default)]
pub(super) struct CallsState {
    link: Option<LinkHandle>,
    phones: usize,
    /// Live calls and recently ended ones, newest first.
    calls: Vec<Call>,
    /// The call the caller popup shows.
    caller: Option<String>,
    /// The call the banner shows.
    banner: Option<String>,
    /// The caller's Smart Coin lookup, for "New order".
    lookup: Option<MemberLookup>,
    /// Callers' names found this session, by their digits.
    names: std::collections::HashMap<String, String>,
    /// When each number was last looked up. As on the old till, a name is
    /// asked again after five minutes, and a failed lookup is retried on the
    /// next call.
    asked: std::collections::HashMap<String, u64>,
    /// Calls that already popped up or showed the banner: a call alerts once,
    /// even when its phone drops off the Wi-Fi and lists it again.
    announced: std::collections::HashSet<String>,
}

/// A caller's name is looked up again after this long (the old till's cache).
const LOOKUP_MS: u64 = 5 * 60 * 1000;

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let c = ui.global::<Calls>();
    on!(app, c, on_toggle, |app, on| {
        if !app.can_manage() {
            app.toast(
                &tr(
                    "Telefonlarni faqat menejer yoqadi yoki oʻchiradi",
                    "Телефоны включает и выключает только менеджер",
                    "Only a manager can switch the phones",
                ),
                "bad",
            );
            app.render_calls();
            return;
        }
        app.set_operator(on);
    });
    on!(app, c, on_new_key, |app| app.new_pairing_key());
    on!(app, c, on_open_panel, |app| {
        app.render_calls();
        app.ui().global::<Calls>().set_panel_open(true);
    });
    on!(app, c, on_close_panel, |app| app.ui().global::<Calls>().set_panel_open(false));
    on!(app, c, on_open_qr, |app| {
        // The QR holds the secret the phones connect with: managers only.
        if !app.can_manage() {
            app.toast(&tr("Telefonni faqat menejer ulaydi", "Телефон подключает только менеджер", "Only a manager can connect a phone"), "bad");
            return;
        }
        app.show_pairing_qr();
    });
    on!(app, c, on_close_qr, |app| app.ui().global::<Calls>().set_qr_open(false));
    on!(app, c, on_pick, |app, id| {
        app.ui().global::<Calls>().set_panel_open(false);
        app.open_caller(&id);
    });
    on!(app, c, on_caller_close, |app| app.close_caller());
    on!(app, c, on_caller_new_order, |app| app.caller_new_order());
    on!(app, c, on_caller_to_ticket, |app| app.caller_to_ticket());
    on!(app, c, on_caller_show_orders, |app| {
        app.close_caller();
        app.show_board_filter(0);
    });
    on!(app, c, on_banner_open, |app| {
        let id = app.calls.borrow_mut().banner.take();
        app.ui().global::<Calls>().set_banner(false);
        if let Some(id) = id {
            app.open_caller(&id);
        }
    });
    on!(app, c, on_banner_close, |app| {
        app.calls.borrow_mut().banner = None;
        app.ui().global::<Calls>().set_banner(false);
    });

    // The first start on a PC that ran Smart POS: phones it had switched on
    // stay on.
    if !app.settings.borrow().operator_decided {
        let was_on = LinkSettings::load_or_create(&link_dir()).is_ok_and(|s| s.enabled);
        let mut s = app.settings.borrow_mut();
        s.operator_decided = true;
        if was_on {
            s.operator = true;
            log::info!("operator phones were on in Smart POS: on here too");
        }
        s.save();
    }
    if app.settings.borrow().operator {
        app.start_link();
    }
    app.render_calls();
}

impl App {
    // --- the link -------------------------------------------------------------

    /// Starts listening for the phones. The pairing (id and secret) lives
    /// where Smart POS kept it, so phones paired with it keep working.
    fn start_link(self: &Rc<Self>) {
        if self.calls.borrow().link.is_some() {
            return;
        }
        let dir = link_dir();
        let started = LinkSettings::load_or_create(&dir).and_then(|mut settings| {
            settings.enabled = true;
            let _ = settings.save(&dir);
            let name = {
                let s = self.settings.borrow();
                if s.device_name.trim().is_empty() { alpha_pos_link::computer_name() } else { s.device_name.trim().to_string() }
            };
            let mut config = LinkConfig::new(&settings, name, &dir);
            // Tests keep the link on this computer only.
            if let Some(ip) = std::env::var("ALPHA_POS_LINK_BIND").ok().and_then(|v| v.parse().ok()) {
                config.bind_ip = ip;
            }
            alpha_pos_link::start(config, move |event| {
                let _ = slint::invoke_from_event_loop(move || super::with_app(|app| app.on_link(event)));
            })
        });
        match started {
            Ok(handle) => self.calls.borrow_mut().link = Some(handle),
            Err(e) => self.toast(
                &format!("{}: {e}", tr("Telefonlar bilan ulanib boʻlmadi", "Не удалось включить связь с телефонами", "Could not start the phone link")),
                "bad",
            ),
        }
        self.render_calls();
    }

    fn stop_link(&self) {
        let handle = self.calls.borrow_mut().link.take();
        if let Some(h) = handle {
            h.stop();
        }
        let mut st = self.calls.borrow_mut();
        st.calls.clear();
        st.phones = 0;
        st.banner = None;
    }

    fn set_operator(self: &Rc<Self>, on: bool) {
        {
            let mut s = self.settings.borrow_mut();
            s.operator = on;
            s.save();
        }
        if on {
            self.start_link();
        } else {
            self.stop_link();
            let dir = link_dir();
            if let Ok(mut settings) = LinkSettings::load_or_create(&dir) {
                settings.enabled = false;
                let _ = settings.save(&dir);
            }
            self.close_call_windows();
        }
        self.render_calls();
    }

    fn on_link(self: &Rc<Self>, event: LinkEvent) {
        match event {
            LinkEvent::Status(_) => {}
            LinkEvent::PhoneConnected(_) | LinkEvent::PhoneUpdated(_) | LinkEvent::PhoneDisconnected(_) => {
                let n = self.calls.borrow().link.as_ref().map_or(0, |l| l.phones().len());
                self.calls.borrow_mut().phones = n;
            }
            LinkEvent::Call { change, call } => self.on_call(change, call),
            LinkEvent::CallRecord { .. } => {}
        }
        self.render_calls();
    }

    fn on_call(self: &Rc<Self>, change: CallChange, call: Call) {
        let id = call.id.clone();
        {
            let mut st = self.calls.borrow_mut();
            match st.calls.iter_mut().find(|c| c.id == id) {
                Some(slot) => *slot = call.clone(),
                None => st.calls.insert(0, call.clone()),
            }
            let now = now_ms();
            st.calls.retain(|c| c.state != CallState::Ended || now.saturating_sub(c.ended_at_ms.unwrap_or(now)) < RECENT_MS);
            if change == CallChange::Ended && st.banner.as_deref() == Some(id.as_str()) {
                st.banner = None;
                self.ui().global::<Calls>().set_banner(false);
            }
        }
        if self.ui().global::<Calls>().get_caller_open() && self.calls.borrow().caller.as_deref() == Some(id.as_str()) {
            self.render_caller_head();
        }
        // The old till's rules. A phone set to "cashier" for this till only
        // lists its calls: no popup, no banner, no customer lookup.
        let cashier = call.role == Role::Cashier && !call.legacy;
        // Who it is, for the top bar: a saved customer is shown by name.
        if change != CallChange::Ended && !cashier && self.caller_name(&call).is_none() {
            self.lookup_caller(&call.number);
        }
        // Alerts only for a new call with a number, with someone signed in.
        if change != CallChange::Started || cashier || self.s.borrow().user.is_none() || call.number.is_empty() {
            return;
        }
        let action = alert(&call.number, call.direction, call.state, call.role, call.legacy, self.taking_order());
        if action == Alert::Nothing {
            return;
        }
        {
            let mut st = self.calls.borrow_mut();
            if !st.announced.insert(id.clone()) {
                return; // already shown once: the phone only came back on the Wi-Fi
            }
            if st.announced.len() > 300 {
                let keep: std::collections::HashSet<String> = st.calls.iter().map(|c| c.id.clone()).collect();
                st.announced.retain(|x| keep.contains(x));
            }
        }
        match action {
            Alert::Banner => self.show_banner(&call),
            Alert::Popup => self.open_caller(&id),
            Alert::Nothing => {}
        }
    }

    /// An order is being entered or a sheet is open: a new call must not
    /// cover it (the old till's create-order page and customer panel). The
    /// order screen with an empty ticket is the till's idle home.
    fn taking_order(&self) -> bool {
        let ui = self.ui();
        !self.s.borrow().ticket.is_empty()
            || ui.global::<Payment>().get_open()
            || ui.global::<Member>().get_open()
            || ui.global::<Details>().get_open()
            || ui.global::<MapView>().get_open()
            || ui.global::<OrderState>().get_sizes_open()
            || ui.global::<Keyboard>().get_up()
            || ui.global::<Calls>().get_qr_open()
            || ui.global::<Nav>().get_screen() == Screen::Kitchen
    }

    /// Signing out or switching the phones off closes the call windows; the
    /// phones stay connected (the old till: logout only closes the dialogs).
    pub(super) fn close_call_windows(&self) {
        {
            let mut st = self.calls.borrow_mut();
            st.caller = None;
            st.banner = None;
            st.lookup = None;
        }
        let ui = self.ui();
        let c = ui.global::<Calls>();
        c.set_caller_open(false);
        c.set_banner(false);
        c.set_panel_open(false);
        c.set_qr_open(false);
    }

    fn show_banner(&self, call: &Call) {
        self.calls.borrow_mut().banner = Some(call.id.clone());
        let ui = self.ui();
        let c = ui.global::<Calls>();
        let number = pretty_number(&call.number);
        c.set_banner_text(
            match (call.direction, call.state) {
                (Direction::Outgoing, _) => format!("📞 {number} {}", tr("raqamiga qoʻngʻiroq qilinmoqda", "— исходящий звонок", "— calling out")),
                (_, CallState::Waiting) => format!("📞 {number} {}", tr("kutmoqda", "ждёт на линии", "is waiting")),
                _ => format!("📞 {number} {}", tr("qoʻngʻiroq qilmoqda", "звонит", "is calling")),
            }
            .into(),
        );
        c.set_banner_name(self.caller_name(call).unwrap_or_default().into());
        c.set_banner(true);
    }

    /// The caller's name: what the phone said, what this till learned this
    /// session, or what it saved for that number before.
    fn caller_name(&self, call: &Call) -> Option<String> {
        let st = self.calls.borrow();
        call.customer_name
            .clone()
            .or_else(|| st.names.get(&digits(&call.number)).cloned())
            .or_else(|| st.link.as_ref().and_then(|l| l.customer_name(&call.number)))
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
    }

    /// Looks the number up once: Smart Coin first (it knows the Mini App
    /// names), then the till's own customers (an operator may not ask Smart
    /// Coin, and it works without the internet). A name found goes to the
    /// phones and the till's names file too.
    fn lookup_caller(self: &Rc<Self>, number: &str) {
        let key = digits(number);
        if key.len() < 9 || self.s.borrow().user.is_none() {
            return;
        }
        {
            let now = now_ms();
            let mut st = self.calls.borrow_mut();
            if st.asked.get(&key).is_some_and(|at| now.saturating_sub(*at) < LOOKUP_MS) {
                return;
            }
            if st.asked.len() > 200 {
                st.asked.retain(|_, at| now.saturating_sub(*at) < LOOKUP_MS);
            }
            st.asked.insert(key.clone(), now);
        }
        let failed_key = key.clone();
        let till = self.till();
        let weak = Rc::downgrade(self);
        let number = number.to_string();
        spawn(
            Lane::Side,
            move || {
                // Smart Coin only where the cafe runs it.
                let coins = if crate::brand::smart_coin() {
                    till.member_by_phone(&key).ok().and_then(|m| m.coins.and_then(|c| c.name).or(m.client.and_then(|c| c.name)))
                } else {
                    None
                };
                let name = match coins.filter(|n| !n.trim().is_empty()) {
                    Some(n) => Some(n),
                    None => till.client_by_phone(&key).ok().flatten().and_then(|h| h.client).and_then(|c| c.name),
                };
                Ok::<_, alpha_pos_api::ApiError>((key, name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if res.is_err() {
                    // Not remembered: the next call asks again.
                    app.calls.borrow_mut().asked.remove(&failed_key);
                    return;
                }
                let Ok((key, Some(name))) = res else { return };
                // The banner shows this caller: put the name under the number.
                let on_banner = {
                    let st = app.calls.borrow();
                    st.banner.as_ref().and_then(|id| st.calls.iter().find(|c| &c.id == id)).is_some_and(|c| digits(&c.number) == key)
                };
                app.calls.borrow_mut().names.insert(key, name.clone());
                if let Some(link) = app.calls.borrow().link.as_ref() {
                    let _ = link.send_customer_name(&number, &name);
                }
                if on_banner {
                    app.ui().global::<Calls>().set_banner_name(name.into());
                }
                if app.ui().global::<Calls>().get_caller_open() {
                    app.render_caller_head();
                }
                app.render_calls();
            },
        );
    }

    pub(super) fn render_calls(&self) {
        let ui = self.ui();
        let c = ui.global::<Calls>();
        let st = self.calls.borrow();
        let enabled = self.settings.borrow().operator;
        c.set_enabled(enabled);
        let status = st.link.as_ref().map(|l| l.status());
        let (key, label) = match (&status, enabled) {
            (_, false) => ("off", tr("Oʻchiq", "Выключено", "Off").to_string()),
            (Some(s), _) if s.error.is_some() => ("problem", link_problem(s.error.as_deref().unwrap_or(""))),
            (Some(s), _) if s.listening => (
                "on",
                match st.phones {
                    0 => tr("Yoqilgan · telefon ulanmagan", "Включено · телефон не подключён", "On · no phone connected").to_string(),
                    n => format!("{} · {n} {}", tr("Yoqilgan", "Включено", "On"), tr("ta telefon ulangan", "телефон(а) подключено", "phone(s) connected")),
                },
            ),
            _ => ("off", tr("Ishga tushmoqda…", "Запускается…", "Starting…").to_string()),
        };
        c.set_status(key.into());
        c.set_status_label(label.into());
        c.set_phones(st.phones as i32);
        let live: Vec<CallRow> = st.calls.iter().filter(|x| x.state != CallState::Ended).map(|x| call_row(x, self.caller_name(x))).collect();
        // Recently: one line per number (newest first, at most five), none
        // for a number still on the line or a hidden one, as on the old till.
        let mut seen: std::collections::HashSet<String> =
            st.calls.iter().filter(|x| x.state != CallState::Ended).map(|x| digits(&x.number)).collect();
        let mut ended: Vec<&Call> = st.calls.iter().filter(|x| x.state == CallState::Ended && !digits(&x.number).is_empty()).collect();
        ended.sort_by_key(|x| std::cmp::Reverse(x.ended_at_ms.unwrap_or(x.first_seen_ms)));
        let recent: Vec<CallRow> =
            ended.into_iter().filter(|x| seen.insert(digits(&x.number))).take(5).map(|x| call_row(x, self.caller_name(x))).collect();
        ui.global::<Session>().set_calls(live.len() as i32);
        // The top bar: the call that matters most now, by name when known.
        let top = st
            .calls
            .iter()
            .filter(|x| x.state != CallState::Ended)
            .min_by_key(|x| (!(x.direction == Direction::Incoming && x.state == CallState::Ringing), x.state != CallState::Active));
        match top {
            Some(call) => {
                let (name, number) = top_parts(self.caller_name(call).as_deref(), &call.number);
                c.set_top_name(name.into());
                c.set_top_number(number.into());
                c.set_top_id(call.id.clone().into());
                c.set_top_ringing(call.state == CallState::Ringing);
            }
            None => {
                c.set_top_name(SharedString::new());
                c.set_top_number(SharedString::new());
                c.set_top_id(SharedString::new());
                c.set_top_ringing(false);
            }
        }
        c.set_live(ModelRc::new(VecModel::from(live)));
        c.set_recent(ModelRc::new(VecModel::from(recent)));
    }

    /// A new pairing secret: every phone must scan the new QR.
    fn new_pairing_key(self: &Rc<Self>) {
        if !self.can_manage() {
            return;
        }
        let dir = link_dir();
        let result = LinkSettings::load_or_create(&dir).and_then(|mut s| {
            s.new_secret()?;
            s.save(&dir)
        });
        match result {
            Ok(()) => {
                log::warn!("operator link: a new pairing secret; every phone must scan the new QR");
                // The link restarts with the new secret.
                if self.calls.borrow().link.is_some() {
                    self.stop_link();
                    self.start_link();
                }
                self.show_pairing_qr();
                self.toast(
                    &tr(
                        "Yangi kalit: har bir telefon yangi QR ni skanerlasin",
                        "Новый ключ: каждый телефон должен отсканировать новый QR",
                        "New key: every phone must scan the new QR",
                    ),
                    "good",
                );
            }
            Err(e) => {
                log::warn!("operator link: the new pairing key could not be saved: {e}");
                self.toast(&tr("Yangi kalitni saqlab boʻlmadi", "Не удалось сохранить новый ключ", "The new key could not be saved"), "bad");
            }
        }
    }

    fn show_pairing_qr(&self) {
        let dir = link_dir();
        let pairing = match self.calls.borrow().link.as_ref() {
            Some(l) => Some(l.pairing()),
            None => LinkSettings::load_or_create(&dir).ok().map(|s| LinkConfig::new(&s, alpha_pos_link::computer_name(), &dir).pairing()),
        };
        let Some(pairing) = pairing else { return };
        let ui = self.ui();
        let c = ui.global::<Calls>();
        c.set_qr(qr_image(&pairing.qr_text()));
        c.set_qr_name(pairing.name.clone().into());
        c.set_qr_open(true);
    }

    // --- the caller -----------------------------------------------------------

    fn open_caller(self: &Rc<Self>, id: &str) {
        let Some(call) = self.calls.borrow().calls.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        {
            let mut st = self.calls.borrow_mut();
            st.caller = Some(id.to_string());
            st.lookup = None;
            if st.banner.as_deref() == Some(id) {
                st.banner = None;
            }
        }
        let ui = self.ui();
        ui.global::<Calls>().set_ticket_open(!self.s.borrow().ticket.lines.is_empty());
        let c = ui.global::<Calls>();
        c.set_banner(false);
        c.set_caller_member(Default::default());
        // An earlier caller's lookup may have been dropped mid-way.
        c.set_caller_loading(false);
        self.render_caller_head();
        self.render_caller_orders(&call.number);
        c.set_caller_open(true);

        self.load_history(&call.number);
        // Smart Coin and the customer's name, by phone.
        let digits = digits(&call.number);
        if digits.len() < 9 {
            return;
        }
        c.set_caller_loading(true);
        let till = self.till();
        let weak = Rc::downgrade(self);
        let number = call.number.clone();
        let known_name = call.customer_name.clone();
        let asked_for = id.to_string();
        if !crate::brand::smart_coin() {
            // No Smart Coin here: the name comes from the till's own customers.
            spawn(
                Lane::Side,
                move || Ok::<_, alpha_pos_api::ApiError>(till.client_by_phone(&digits).ok().flatten().and_then(|h| h.client).and_then(|c| c.name)),
                move |res| {
                    let Some(app) = weak.upgrade() else { return };
                    if app.calls.borrow().caller.as_deref() != Some(asked_for.as_str()) || !app.ui().global::<Calls>().get_caller_open() {
                        return;
                    }
                    let ui = app.ui();
                    let c = ui.global::<Calls>();
                    c.set_caller_loading(false);
                    let Ok(Some(name)) = res.map(|n| n.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())) else { return };
                    if known_name.as_deref() != Some(name.as_str())
                        && let Some(link) = app.calls.borrow().link.as_ref()
                    {
                        let _ = link.send_customer_name(&number, &name);
                    }
                    c.set_caller_name(name.into());
                },
            );
            return;
        }
        spawn(
            Lane::Side,
            move || till.member_by_phone(&digits),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                // Another caller's window opened (or it closed) while this
                // lookup ran: their name and Smart Coin card must not land
                // on it, or "New order" credits the wrong customer.
                if app.calls.borrow().caller.as_deref() != Some(asked_for.as_str()) || !app.ui().global::<Calls>().get_caller_open() {
                    return;
                }
                let ui = app.ui();
                let c = ui.global::<Calls>();
                c.set_caller_loading(false);
                let Ok(member) = res else { return };
                let name = member
                    .coins
                    .as_ref()
                    .and_then(|x| x.name.clone())
                    .or_else(|| member.client.as_ref().and_then(|x| x.name.clone()))
                    .filter(|n| !n.trim().is_empty());
                if let Some(name) = &name {
                    if known_name.as_deref() != Some(name.as_str())
                        && let Some(link) = app.calls.borrow().link.as_ref()
                    {
                        let _ = link.send_customer_name(&number, name);
                    }
                    c.set_caller_name(name.clone().into());
                }
                if member.coins.as_ref().is_some_and(|x| x.found) {
                    c.set_caller_member(member_card(Some(&member)));
                }
                app.calls.borrow_mut().lookup = Some(member);
            },
        );
    }

    fn render_caller_head(&self) {
        let st = self.calls.borrow();
        let Some(call) = st.caller.as_ref().and_then(|id| st.calls.iter().find(|c| &c.id == id)) else {
            return;
        };
        let ui = self.ui();
        let c = ui.global::<Calls>();
        c.set_caller_number(pretty_number(&call.number).into());
        if let Some(name) = self.caller_name(call) {
            c.set_caller_name(name.into());
        } else if st.lookup.is_none() {
            c.set_caller_name(SharedString::new());
        }
        c.set_caller_incoming(call.direction == Direction::Incoming);
        c.set_caller_state(call.state.as_str().into());
        c.set_caller_state_label(state_label(call.state));
    }

    /// The caller's orders still in play, from the board.
    fn render_caller_orders(&self, number: &str) {
        // The national digits, however the phone wrote the number.
        let tail = crate::phone::tail(number);
        let rows: Vec<CallerOrder> = self
            .board_orders()
            .into_iter()
            .filter(|o| o.status != OrderStatus::Cancelled && (!o.is_paid || o.status != OrderStatus::Ready))
            .filter(|o| !matches!(o.status, OrderStatus::Completed) || !o.is_paid)
            .filter(|o| {
                let phone = o.phone_number.as_deref().or(o.customer.as_ref().and_then(|c| c.phone.as_deref())).unwrap_or("");
                tail.as_ref().is_some_and(|tail| digits(phone).ends_with(tail.as_str()))
            })
            .take(5)
            .map(|o| CallerOrder {
                id: o.id as i32,
                number: o.number().into(),
                status: status_key(o.status).into(),
                status_label: status_label(o.status),
                total: o.total_amount.display().into(),
                paid: o.is_paid,
            })
            .collect();
        self.ui().global::<Calls>().set_caller_orders(ModelRc::new(VecModel::from(rows)));
    }

    fn close_caller(&self) {
        self.calls.borrow_mut().caller = None;
        self.ui().global::<Calls>().set_caller_open(false);
    }

    /// "New order": a fresh ticket with the caller's phone (and Smart Coin
    /// card) on it; a draft being built is set aside, as from the board.
    pub(super) fn caller_new_order(self: &Rc<Self>) {
        let (number, lookup) = {
            let st = self.calls.borrow();
            let number = st.caller.as_ref().and_then(|id| st.calls.iter().find(|c| &c.id == id)).map(|c| c.number.clone());
            (number, st.lookup.clone())
        };
        self.close_caller();
        let Some(number) = number else { return };
        self.fresh_ticket_keeping_draft();
        match lookup {
            Some(member) => self.attach_member(member),
            None => {
                let phone = digits(&number);
                self.s.borrow_mut().ticket.phone = Some(crate::phone::full(&phone).unwrap_or(phone));
                self.render_ticket();
            }
        }
        self.ui().global::<Nav>().set_screen(Screen::Order);
    }

    /// The caller's number goes on the order being typed (a phone order
    /// taken while they are still on the line), with their Smart Coin card.
    fn caller_to_ticket(self: &Rc<Self>) {
        let (number, lookup) = {
            let st = self.calls.borrow();
            let number = st.caller.as_ref().and_then(|id| st.calls.iter().find(|c| &c.id == id)).map(|c| c.number.clone());
            (number, st.lookup.clone())
        };
        self.close_caller();
        let Some(number) = number else { return };
        let phone = digits(&number);
        let phone = crate::phone::full(&phone).unwrap_or(phone);
        let order = {
            let mut s = self.s.borrow_mut();
            s.ticket.phone = Some(phone.clone());
            s.ticket.order_id
        };
        // Already on the till: the till gets the number too.
        if let Some(order_id) = order {
            let p = phone.clone();
            self.edit_on_till(move |till| till.set_phone(order_id, &p), order_id);
        }
        match lookup {
            Some(member) => self.attach_member(member),
            None => self.render_ticket(),
        }
        log::info!("caller's number put on the order being typed");
        self.toast(
            &format!("{} · {}", tr("Raqam buyurtmaga qoʻshildi", "Номер добавлен в заказ", "Number added to the order"), pretty_number(&number)),
            "good",
        );
        self.ui().global::<Nav>().set_screen(Screen::Order);
    }

    /// Tells the phones an order was made for their caller.
    pub(super) fn tell_phones_order(&self, phone: &str, order_id: i64) {
        let key = digits(phone);
        self.calls.borrow_mut().asked.retain(|k, _| !(k.ends_with(&key) || key.ends_with(k.as_str())));
        if let Some(link) = self.calls.borrow().link.as_ref() {
            let number = if phone.len() == 12 { format!("+{phone}") } else { phone.to_string() };
            link.send_order_created(&number, order_id.max(0) as u64);
        }
    }
}

/// Where the phone pairing lives: Smart POS kept it in
/// %PROGRAMDATA%\AlphaPOS, so paired phones keep working after the switch.
fn link_dir() -> PathBuf {
    match std::env::var("PROGRAMDATA") {
        Ok(p) if cfg!(windows) => PathBuf::from(p).join("AlphaPOS"),
        _ => config::dir(),
    }
}

fn call_row(call: &Call, name: Option<String>) -> CallRow {
    let when = if call.state == CallState::Ended { call.ended_at_ms.unwrap_or(call.first_seen_ms) } else { call.first_seen_ms };
    CallRow {
        id: call.id.clone().into(),
        number: pretty_number(&call.number).into(),
        name: name.unwrap_or_default().into(),
        state: call.state.as_str().into(),
        state_label: state_label(call.state),
        incoming: call.direction == Direction::Incoming,
        time: time::hm((when / 1000) as i64).into(),
    }
}

/// What a new call shows (the old till's `callAlert`): an operator-phone
/// call pops up when it starts ringing (incoming) or is dialled (outgoing);
/// a call waiting behind another, or one that comes while an order is being
/// entered, gets the banner; an incoming call first seen already answered
/// shows nothing. A protocol 2 phone's call always pops up, as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alert {
    Nothing,
    Banner,
    Popup,
}

fn alert(number: &str, direction: Direction, state: CallState, role: Role, legacy: bool, taking_order: bool) -> Alert {
    if number.is_empty() || state == CallState::Ended {
        return Alert::Nothing;
    }
    if legacy {
        return Alert::Popup;
    }
    if role == Role::Cashier {
        return Alert::Nothing;
    }
    if state == CallState::Waiting {
        return Alert::Banner;
    }
    let started = match direction {
        Direction::Incoming => state == CallState::Ringing,
        Direction::Outgoing => matches!(state, CallState::Ringing | CallState::Active),
    };
    match (started, taking_order) {
        (false, _) => Alert::Nothing,
        (true, true) => Alert::Banner,
        (true, false) => Alert::Popup,
    }
}

#[cfg(test)]
mod alert_tests {
    use super::*;

    const N: &str = "+998901234567";

    #[test]
    fn the_old_tills_rules() {
        use CallState::*;
        use Direction::*;
        let op = |d, s, busy| alert(N, d, s, Role::Operator, false, busy);
        assert_eq!(op(Incoming, Ringing, false), Alert::Popup);
        assert_eq!(op(Incoming, Ringing, true), Alert::Banner);
        assert_eq!(op(Incoming, Active, false), Alert::Nothing);
        assert_eq!(op(Incoming, Waiting, false), Alert::Banner);
        assert_eq!(op(Outgoing, Active, false), Alert::Popup);
        assert_eq!(op(Outgoing, Ringing, true), Alert::Banner);
        assert_eq!(alert(N, Incoming, Ringing, Role::Cashier, false, false), Alert::Nothing);
        assert_eq!(alert(N, Incoming, Waiting, Role::Cashier, false, false), Alert::Nothing);
        // Protocol 2 phones: every start pops up, as on the old till.
        assert_eq!(alert(N, Incoming, Active, Role::Operator, true, true), Alert::Popup);
        assert_eq!(alert("", Incoming, Ringing, Role::Operator, false, false), Alert::Nothing);
    }
}

fn state_label(s: CallState) -> SharedString {
    match s {
        CallState::Ringing => tr("Qoʻngʻiroq qilmoqda", "Звонит", "Ringing"),
        CallState::Active => tr("Suhbatda", "Разговор", "Talking"),
        CallState::Waiting => tr("Kutmoqda", "Ждёт", "Waiting"),
        CallState::Ended => tr("Tugadi", "Завершён", "Ended"),
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// "+998901234567" -> "+998 90 123 45 67" ("+905321234567" -> "+90 532 123
/// 45 67" in Istanbul).
fn pretty_number(number: &str) -> String {
    crate::phone::pretty_any(number)
}

/// The phone link's problem (it speaks English) in the cashier's language.
fn link_problem(error: &str) -> String {
    let low = error.to_lowercase();
    if low.contains("port") || low.contains("8765") || low.contains("8766") {
        tr(
            "8765-port band: Alpha POS serverini 1.0.50 ga yangilang va kompyuterni qayta yoqing",
            "Порт 8765 занят: обновите сервер Alpha POS до 1.0.50 и перезагрузите компьютер",
            error,
        )
        .to_string()
    } else {
        tr("Telefonlar ulanmayapti — kompyuterni qayta yoqib koʻring", "Телефоны не подключаются — перезагрузите компьютер", error).to_string()
    }
}

/// The top bar's caller: the saved customer's name (empty when unknown) and
/// the number as people read it.
fn top_parts(name: Option<&str>, number: &str) -> (String, String) {
    let shown = if digits(number).is_empty() { tr("Yashirin raqam", "Скрытый номер", "Hidden number").to_string() } else { pretty_number(number) };
    (name.map(str::trim).unwrap_or_default().to_string(), shown)
}

#[cfg(test)]
mod top_line_tests {
    use super::top_parts;

    #[test]
    fn a_saved_customer_shows_by_name_then_number() {
        assert_eq!(top_parts(Some(" Aziza "), "+998901234567"), ("Aziza".to_string(), "+998 90 123 45 67".to_string()));
        if crate::phone::plan() == crate::phone::TURKEY {
            assert_eq!(top_parts(None, "5321234567"), (String::new(), "532 123 45 67".to_string()));
            assert_eq!(top_parts(None, "+905321234567"), (String::new(), "+90 532 123 45 67".to_string()));
        } else {
            assert_eq!(top_parts(None, "901234567"), (String::new(), "90 123 45 67".to_string()));
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A QR code as a crisp picture, drawn by the receipt engine.
pub(super) fn qr_image(text: &str) -> Image {
    let mut doc = Doc::new();
    doc.qr(text.to_string(), 100);
    let bitmap = alpha_pos_print::render(&doc, &RenderOptions { width_dots: 300, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 });
    let rgba = bitmap.to_rgba();
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, bitmap.width, bitmap.height))
}
