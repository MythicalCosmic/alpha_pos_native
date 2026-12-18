//! The orders board: every order of the day with its status, where it came
//! from and what can be done with it next (accept a QR order, mark it ready,
//! hand it over, pay, edit, cancel or refund). Live socket events keep it
//! current; they are only wake-up hints, the board always re-reads the till.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use alpha_pos_api::{ApiError, OrderQuery, Till, live::LiveEvent};
use alpha_pos_core::model::{Courier, Order, OrderStatus, OrderType, Origin};
use alpha_pos_core::ticket::Ticket;
use alpha_pos_core::{Money, time};
use slint::{ComponentHandle, ModelRc, SharedString, TimerMode, VecModel};

use super::{App, Parked, mask_phone, method_tone, sync_rows};
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, CourierRow, DetailLine, DetailPayment, Nav, OrderDetail, OrderRow, Orders, Screen, SegmentItem, Session};

const ACTIVE: usize = 0;
const UNPAID: usize = 1;
const ONLINE: usize = 2;

#[derive(Default)]
pub(super) struct Board {
    orders: Vec<Order>,
    filter: usize,
    query: String,
    selected: Option<i64>,
    /// Online orders the cashier has opened (the others glow).
    seen: HashSet<i64>,
    loading: bool,
    /// Another refresh was asked for while one was running.
    again: bool,
    reason: Option<usize>,
    filter_labels: Vec<String>,
    couriers: Vec<Courier>,
}

/// What the big button on an order does next.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Accept,
    Pay,
    Ready,
    Complete,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let o = ui.global::<Orders>();
    o.set_rows(ModelRc::from(app.board_rows.clone()));
    o.set_col_new(ModelRc::from(app.board_cols[0].clone()));
    o.set_col_cooking(ModelRc::from(app.board_cols[1].clone()));
    o.set_col_ready(ModelRc::from(app.board_cols[2].clone()));
    o.set_reasons(ModelRc::new(VecModel::from(reasons())));
    on!(app, o, on_pick_filter, |app, i| app.board_filter(i as usize));
    on!(app, o, on_search, |app, q| app.board_search(&q));
    on!(app, o, on_select, |app, id| app.board_select(id as i64));
    on!(app, o, on_refresh, |app| app.refresh_board());
    on!(app, o, on_primary_action, |app| app.board_primary());
    on!(app, o, on_edit, |app| app.board_edit());
    on!(app, o, on_print, |app| app.board_print());
    on!(app, o, on_cancel_ask, |app| app.board_cancel_ask());
    on!(app, o, on_cancel_pick, |app, i| app.board_cancel_pick(i as usize));
    on!(app, o, on_cancel_confirm, |app| app.board_cancel_confirm());
    on!(app, o, on_cancel_close, |app| app.ui().global::<Orders>().set_cancel_open(false));
    on!(app, o, on_courier_ask, |app| app.courier_ask());
    on!(app, o, on_courier_pick, |app, pk| app.courier_set(Some(pk as i64)));
    on!(app, o, on_courier_clear, |app| app.courier_set(None));
    on!(app, o, on_courier_close, |app| app.ui().global::<Orders>().set_couriers_open(false));

    // A slow heartbeat: ages tick on and a missed event is caught up.
    let weak = Rc::downgrade(app);
    app.board_tick.start(TimerMode::Repeated, Duration::from_secs(30), move || {
        let Some(app) = weak.upgrade() else { return };
        if app.s.borrow().user.is_some() {
            let on_board = app.ui().global::<Nav>().get_screen() == Screen::Orders;
            if on_board || !app.ui().global::<Session>().get_online() {
                app.refresh_board();
            } else {
                app.render_board();
            }
        }
    });
}

impl App {
    // --- loading ------------------------------------------------------------

    /// Re-reads the active orders and the latest ones. Calls that arrive
    /// while a read runs are folded into one more read afterwards.
    pub(super) fn refresh_board(self: &Rc<Self>) {
        if self.s.borrow().user.is_none() {
            return;
        }
        {
            let mut b = self.board.borrow_mut();
            if b.loading {
                b.again = true;
                return;
            }
            b.loading = true;
            if b.orders.is_empty() {
                self.ui().global::<Orders>().set_loading(true);
            }
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || load(&till),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let again = {
                    let mut b = app.board.borrow_mut();
                    b.loading = false;
                    std::mem::take(&mut b.again)
                };
                app.ui().global::<Orders>().set_loading(false);
                match res {
                    Ok(orders) => {
                        app.board.borrow_mut().orders = orders;
                        app.render_board();
                    }
                    Err(e) if app.ui().global::<Nav>().get_screen() == Screen::Orders => app.fail(&e),
                    Err(_) => {}
                }
                if again {
                    app.refresh_board();
                }
            },
        );
    }

    /// The numbers of today's Telegram orders as their customers know them
    /// (from each order's note; the till's own number for them is not it),
    /// for screens fed by lists that only carry the till's (the hall board).
    pub(super) fn order_numbers(&self) -> std::collections::HashMap<i64, String> {
        self.board
            .borrow()
            .orders
            .iter()
            .filter(|o| o.order_origin == Origin::Telegram)
            .map(|o| (o.id, o.number()))
            .collect()
    }

    /// Many events in a burst (a rush, a sync) become one read.
    pub(super) fn refresh_board_soon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.board_soon.start(TimerMode::SingleShot, Duration::from_millis(400), move || {
            if let Some(app) = weak.upgrade() {
                app.refresh_board();
            }
        });
    }

    /// Live socket events, on the UI thread.
    pub(super) fn on_live(self: &Rc<Self>, event: LiveEvent) {
        let ui = self.ui();
        match event {
            LiveEvent::Connected => {
                ui.global::<Session>().set_online(true);
                self.refresh_board_soon();
            }
            LiveEvent::Disconnected(_) => ui.global::<Session>().set_online(false),
            LiveEvent::Order { event, id, number, status, origin, .. } => {
                self.kitchen_after_accept(id, &status);
                let online = origin == "TELEGRAM" || origin == "QR";
                if event == "created" && online && self.s.borrow().user.is_some() {
                    let from = if origin == "QR" { "QR" } else { "Telegram" };
                    if origin == "TELEGRAM" {
                        // The event carries the till's number; the customer's
                        // is in the order's note.
                        let till = self.till();
                        let weak = Rc::downgrade(self);
                        spawn(
                            Lane::Side,
                            move || till.order(id),
                            move |res| {
                                let Some(app) = weak.upgrade() else { return };
                                let shown = res.map(|o| o.number()).unwrap_or(number);
                                app.toast(&format!("{} · Telegram #{shown}", tr("Yangi buyurtma", "Новый заказ", "New order")), "good");
                            },
                        );
                    } else {
                        self.toast(&format!("{} · {from} #{number}", tr("Yangi buyurtma", "Новый заказ", "New order")), "good");
                    }
                    let (on, level) = {
                        let s = self.settings.borrow();
                        (s.sounds && s.sound_online, s.sound_volume as usize)
                    };
                    if on && !self.is_kitchen() {
                        crate::sound::chime(level);
                    }
                }
                self.refresh_board_soon();
                // Any PC showing the kitchen (a chef signed in on a till PC
                // too, not only a PC set up as the kitchen) re-reads at once.
                if self.is_kitchen() || ui.global::<Nav>().get_screen() == Screen::Kitchen {
                    self.refresh_kitchen_soon();
                }
                self.refresh_queue_board();
                if origin == "TELEGRAM" {
                    self.print_online_orders();
                    // A till server before 1.0.50 lets the receipt be claimed
                    // only two seconds after the order lands: look again then,
                    // and once more, instead of waiting for the 45 s round.
                    for wait in [2_600, 6_000] {
                        let weak = Rc::downgrade(self);
                        slint::Timer::single_shot(Duration::from_millis(wait), move || {
                            if let Some(app) = weak.upgrade() {
                                app.print_online_orders();
                            }
                        });
                    }
                }
            }
            LiveEvent::Courier { .. } => {}
        }
    }

    // --- the list -----------------------------------------------------------

    fn board_filter(&self, i: usize) {
        self.set_board_filter(i);
        self.render_board();
    }

    pub(super) fn set_board_filter(&self, i: usize) {
        self.board.borrow_mut().filter = i;
    }

    fn board_search(&self, q: &str) {
        self.board.borrow_mut().query = q.trim().to_lowercase();
        self.render_board();
    }

    fn board_select(self: &Rc<Self>, id: i64) {
        {
            let mut b = self.board.borrow_mut();
            b.selected = Some(id);
            b.seen.insert(id);
        }
        self.render_board();
        // The list shape is enough to show; the detail adds kitchen progress.
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.order(id),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if let Ok(order) = res {
                    app.board_store(order);
                    app.render_board();
                }
            },
        );
    }

    /// Replaces (or adds) one order in the board's copy.
    fn board_store(&self, order: Order) {
        let mut b = self.board.borrow_mut();
        match b.orders.iter_mut().find(|o| o.id == order.id) {
            Some(slot) => *slot = order,
            None => b.orders.insert(0, order),
        }
    }

    /// The orders the board holds (active and latest).
    pub(super) fn board_orders(&self) -> Vec<Order> {
        self.board.borrow().orders.clone()
    }

    fn selected_order(&self) -> Option<Order> {
        let b = self.board.borrow();
        b.selected.and_then(|id| b.orders.iter().find(|o| o.id == id).cloned())
    }

    pub(super) fn render_board(&self) {
        let ui = self.ui();
        let o = ui.global::<Orders>();
        // An operator sees online and delivery orders only (the till answers
        // so too; this also holds against an older till).
        let operator = self.is_operator();
        let b = self.board.borrow();
        // Old orders nobody closed are noise on the active board: "active"
        // means made in the last 10 hours (they stay under All and Unpaid).
        let now = time::now();
        let recent = |x: &Order| x.created_at.as_deref().and_then(time::parse).is_some_and(|t| now - t < 10 * 3600);
        // A ready order that is paid is done for the till: it leaves the board
        // two minutes after it was ready or paid, whichever came later. One
        // still to pay (pay later) stays until the money comes.
        let gone = |x: &Order| {
            x.status == OrderStatus::Ready
                && x.is_paid
                && [x.ready_at.as_deref(), x.paid_at.as_deref()].into_iter().flatten().filter_map(time::parse).max().is_some_and(|t| now - t >= 2 * 60)
        };
        let is_active = |x: &Order| matches!(x.status, OrderStatus::Open | OrderStatus::Preparing | OrderStatus::Ready) && recent(x) && !gone(x);
        let is_unpaid = |x: &Order| !x.is_paid && x.status != OrderStatus::Cancelled;
        let is_online = |x: &Order| matches!(x.order_origin, Origin::Telegram | Origin::Qr);
        let visible = |x: &Order| !operator || is_online(x) || x.order_type == OrderType::Delivery;
        let count = |f: &dyn Fn(&Order) -> bool| b.orders.iter().filter(|x| visible(x) && f(x)).count();
        let (n_active, n_unpaid, n_online) = (count(&is_active), count(&is_unpaid), count(&|x: &Order| is_online(x) && is_active(x)));
        ui.global::<Session>().set_open_orders(n_active as i32);

        let labels = vec![
            with_count(&tr("Faol", "Активные", "Active"), n_active),
            with_count(&tr("Toʻlanmagan", "Не оплачены", "Unpaid"), n_unpaid),
            with_count(&tr("Onlayn", "Онлайн", "Online"), n_online),
            tr("Hammasi", "Все", "All").to_string(),
        ];
        drop(b);
        if self.board.borrow().filter_labels != labels {
            o.set_filters(ModelRc::new(VecModel::from(labels.iter().map(|l| SegmentItem { label: l.into(), icon: Default::default() }).collect::<Vec<_>>())));
            self.board.borrow_mut().filter_labels = labels;
        }
        let b = self.board.borrow();
        o.set_filter(b.filter as i32);

        let digits: String = b.query.chars().filter(char::is_ascii_digit).collect();
        let matches_query = |x: &Order| {
            if b.query.is_empty() {
                return true;
            }
            let phone = x.phone_number.as_deref().or(x.customer.as_ref().and_then(|c| c.phone.as_deref())).unwrap_or("");
            let name = x.customer.as_ref().and_then(|c| c.name.as_deref()).unwrap_or("").to_lowercase();
            x.number() == digits || (!digits.is_empty() && digits.len() >= 2 && phone.contains(&digits)) || (!name.is_empty() && name.contains(&b.query))
        };
        let mut list: Vec<&Order> = b
            .orders
            .iter()
            .filter(|x| visible(x))
            .filter(|x| match b.filter {
                ACTIVE => is_active(x),
                UNPAID => is_unpaid(x),
                ONLINE => is_online(x) && !gone(x),
                _ => true,
            })
            .filter(|x| matches_query(x))
            .collect();
        let created = |x: &Order| x.created_at.as_deref().and_then(time::parse).unwrap_or(x.id);
        if b.filter == ACTIVE {
            // New QR orders wait for a yes; priority app orders jump the queue.
            list.sort_by_key(|x| (x.status != OrderStatus::Open, !x.priority(), std::cmp::Reverse(created(x))));
        } else {
            list.sort_by_key(|x| std::cmp::Reverse(created(x)));
        }
        let rows: Vec<OrderRow> = list.iter().map(|x| order_row(x, is_active(x), is_online(x) && is_active(x) && !b.seen.contains(&x.id))).collect();
        // Active and online orders as a board, by where they are.
        let board = b.filter == ACTIVE || b.filter == ONLINE;
        o.set_board_mode(board);
        for (col, status) in self.board_cols.iter().zip(["open", "preparing", "ready"]) {
            let cards: Vec<OrderRow> = if board { rows.iter().filter(|r| r.status == status).cloned().collect() } else { Vec::new() };
            sync_rows(col, cards);
        }
        sync_rows(&self.board_rows, rows);
        let (title, text) = match b.filter {
            ACTIVE => (
                tr("Faol buyurtma yoʻq", "Активных заказов нет", "No active orders"),
                tr("Yangi buyurtmalar shu yerda paydo boʻladi", "Новые заказы появятся здесь", "New orders show up here"),
            ),
            UNPAID => (tr("Hammasi toʻlangan", "Всё оплачено", "Everything is paid"), SharedString::new()),
            ONLINE => (
                tr("Onlayn buyurtma yoʻq", "Онлайн-заказов нет", "No online orders"),
                tr("Telegram va QR buyurtmalar shu yerda", "Заказы из Telegram и по QR — здесь", "Telegram and QR orders show here"),
            ),
            _ => (tr("Buyurtma yoʻq", "Заказов нет", "No orders"), SharedString::new()),
        };
        o.set_empty_title(if b.query.is_empty() { title } else { tr("Hech narsa topilmadi", "Ничего не найдено", "Nothing found") });
        o.set_empty_text(if b.query.is_empty() { text } else { SharedString::new() });

        let selected = b.selected.and_then(|id| b.orders.iter().find(|x| x.id == id)).cloned();
        drop(b);
        self.render_order_detail(selected.as_ref());
    }

    fn render_order_detail(&self, order: Option<&Order>) {
        let ui = self.ui();
        let o = ui.global::<Orders>();
        let Some(order) = order else {
            o.set_has_detail(false);
            return;
        };
        let methods = self.s.borrow().methods.clone();
        o.set_detail(order_detail(order, &methods));
        o.set_can_courier(order.order_type == OrderType::Delivery && !matches!(order.status, OrderStatus::Cancelled | OrderStatus::Completed));
        let (primary, label) = primary_of(next_step(order, self.can_manage()));
        o.set_primary(primary.into());
        o.set_primary_label(label);
        o.set_can_edit(!order.is_paid && order.status == OrderStatus::Preparing);
        o.set_can_print(order.status != OrderStatus::Cancelled);
        // An operator calls off an unpaid online order or delivery (the customer
        // cancels on the phone); a paid one is a refund, a manager's.
        // The till server lets every cashier cancel an unpaid order (only
        // waiters need "order.cancel"), so the till does too.
        let cashier = self.s.borrow().user.as_ref().is_some_and(|u| u.role == alpha_pos_core::model::Role::Cashier);
        let may_cancel = if order.is_paid { self.can("order.refund") } else { self.can("order.cancel") || self.is_operator() || cashier };
        o.set_can_cancel(order.status != OrderStatus::Cancelled && may_cancel);
        o.set_cancel_label(if order.is_paid { tr("Qaytarish", "Возврат", "Refund") } else { tr("Bekor qilish", "Отменить", "Cancel") });
        o.set_has_detail(true);
    }

    // --- actions ------------------------------------------------------------

    fn board_primary(self: &Rc<Self>) {
        let Some(order) = self.selected_order() else {
            return;
        };
        let id = order.id;
        match next_step(&order, self.can_manage()) {
            Some(Next::Accept) => self.board_call_then(
                id,
                move |t| t.set_status(id, "PREPARING"),
                tr("Qabul qilindi", "Принят", "Accepted"),
                |app, order| {
                    // An accepted QR order goes to the kitchen now. A Telegram
                    // order's receipt and kitchen ticket come from the till's
                    // print queue once it is confirmed: printing here too
                    // would give the kitchen the order twice. An older till
                    // (1.0.47) queued it before Accept: its receipt printed
                    // then, and its kitchen ticket waited for this.
                    let held = app.print.borrow_mut().kitchen_on_accept.remove(&order.id);
                    if held || !matches!(order.order_origin, Origin::Telegram) {
                        app.print_kitchen(order);
                    }
                },
            ),
            Some(Next::Ready) => self.board_call(id, move |t| t.order_ready(id).map(|_| ()), tr("Tayyor deb belgilandi", "Отмечен готовым", "Marked ready")),
            Some(Next::Complete) => self.board_call(id, move |t| t.set_status(id, "COMPLETED"), tr("Berildi", "Выдан", "Handed over")),
            Some(Next::Pay) => {
                // The board's copy can be minutes old (dishes added since):
                // the sheet asks for what the till has now.
                let till = self.till();
                let weak = Rc::downgrade(self);
                spawn(
                    Lane::Order,
                    move || till.order(id),
                    move |res| {
                        let Some(app) = weak.upgrade() else { return };
                        match res {
                            Ok(fresh) if !fresh.is_paid => {
                                app.board_store(fresh.clone());
                                app.open_order_in_ticket(&fresh);
                                app.s.borrow_mut().from_board = true;
                                app.open_payment();
                            }
                            Ok(fresh) => {
                                app.board_store(fresh);
                                app.render_board();
                                app.toast(&tr("Bu buyurtma allaqachon toʻlangan", "Этот заказ уже оплачен", "This order is already paid"), "good");
                            }
                            Err(e) => app.fail(&e),
                        }
                    },
                );
            }
            None => {}
        }
    }

    /// Opens the order on the order screen to add or change dishes.
    fn board_edit(self: &Rc<Self>) {
        let Some(order) = self.selected_order() else {
            return;
        };
        self.open_order_in_ticket(&order);
        self.render_ticket();
        self.render_products();
        self.ui().global::<Nav>().set_screen(Screen::Order);
    }

    fn board_print(self: &Rc<Self>) {
        if let Some(order) = self.selected_order() {
            self.print_receipt(&order, true);
        }
    }

    fn board_cancel_ask(&self) {
        let Some(order) = self.selected_order() else {
            return;
        };
        let ui = self.ui();
        let o = ui.global::<Orders>();
        // The commonest reason is picked already: cancelling is two taps.
        self.board.borrow_mut().reason = Some(0);
        o.set_reason(0);
        if order.is_paid {
            o.set_cancel_title(format!("#{} · {} {}", order.number(), order.total_amount.display(), tr("qaytarilsinmi?", "вернуть?", "refund?")).into());
            o.set_cancel_note(tr(
                "Pul kassadan qaytariladi va smenada qayd etiladi",
                "Деньги вернутся из кассы, возврат запишется в смену",
                "The money goes back from the drawer and the refund is recorded on the shift",
            ));
        } else {
            o.set_cancel_title(format!("#{} {}", order.number(), tr("bekor qilinsinmi?", "отменить?", "cancel?")).into());
            o.set_cancel_note(tr("Buyurtma oshxonadan ham olib tashlanadi", "Заказ уберётся и с кухни", "The order also leaves the kitchen"));
        }
        o.set_cancel_open(true);
    }

    fn board_cancel_pick(&self, i: usize) {
        self.board.borrow_mut().reason = Some(i);
        self.ui().global::<Orders>().set_reason(i as i32);
    }

    fn board_cancel_confirm(self: &Rc<Self>) {
        let Some(order) = self.selected_order() else {
            return;
        };
        let Some(reason) = self.board.borrow().reason.and_then(|i| reasons().get(i).map(|r| r.to_string())) else {
            return;
        };
        let id = order.id;
        let key = alpha_pos_api::new_key();
        let done = if order.is_paid {
            tr("Pul qaytarildi", "Возврат оформлен", "Refunded")
        } else {
            tr("Bekor qilindi", "Отменён", "Cancelled")
        };
        self.ui().global::<Orders>().set_cancel_open(false);
        self.board_call(id, move |t| t.cancel(id, &reason, &key), done);
    }

    /// Runs one change on the till, then re-reads that order and the board.
    fn board_call(self: &Rc<Self>, id: i64, call: impl FnOnce(&Till) -> alpha_pos_api::Result<()> + Send + 'static, done: SharedString) {
        self.board_call_then(id, call, done, |_, _| {});
    }

    /// `board_call`, then `then` with the order as the till now has it.
    fn board_call_then(
        self: &Rc<Self>,
        id: i64,
        call: impl FnOnce(&Till) -> alpha_pos_api::Result<()> + Send + 'static,
        done: SharedString,
        then: impl FnOnce(&Rc<App>, &Order) + 'static,
    ) {
        let ui = self.ui();
        ui.global::<Orders>().set_busy(true);
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || {
                call(&till)?;
                till.order(id)
            },
            move |res: Result<Order, ApiError>| {
                let Some(app) = weak.upgrade() else { return };
                app.ui().global::<Orders>().set_busy(false);
                match res {
                    Ok(order) => {
                        then(&app, &order);
                        app.board_store(order);
                        app.render_board();
                        app.toast(&done, "good");
                    }
                    Err(e) => app.fail(&e),
                }
                app.refresh_board();
            },
        );
    }

    // --- couriers ---------------------------------------------------------------

    fn courier_ask(self: &Rc<Self>) {
        let ui = self.ui();
        let o = ui.global::<Orders>();
        o.set_couriers_loading(true);
        o.set_couriers_open(true);
        self.render_couriers();
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.couriers(),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                app.ui().global::<Orders>().set_couriers_loading(false);
                match res {
                    Ok(mut list) => {
                        list.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.cmp(&b.name)));
                        app.board.borrow_mut().couriers = list;
                        app.render_couriers();
                    }
                    Err(e) => app.fail(&e),
                }
            },
        );
    }

    fn render_couriers(&self) {
        let current = self.selected_order().and_then(|o| o.courier_assignment.map(|c| c.pk));
        let rows: Vec<CourierRow> = self
            .board
            .borrow()
            .couriers
            .iter()
            .map(|c| CourierRow {
                pk: c.pk as i32,
                name: c.name.clone().into(),
                detail: [
                    Some(if c.online { tr("Onlayn", "В сети", "Online").to_string() } else { tr("Oflayn", "Не в сети", "Offline").to_string() }),
                    c.vehicle.clone().filter(|v| !v.is_empty()),
                    c.plate.clone().filter(|v| !v.is_empty()),
                    // A courier is staff: the cashier calls them.
                    c.phone.clone().filter(|v| !v.is_empty()).map(|p| crate::receipts::pretty_phone(&p)),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
                .into(),
                online: c.online,
                current: current == Some(c.pk),
            })
            .collect();
        self.ui().global::<Orders>().set_couriers(ModelRc::new(VecModel::from(rows)));
    }

    /// Sends the order with this courier (or none), then re-reads it.
    fn courier_set(self: &Rc<Self>, courier: Option<i64>) {
        let Some(order) = self.selected_order() else {
            return;
        };
        let id = order.id;
        let address = order.delivery_address.clone();
        self.ui().global::<Orders>().set_couriers_open(false);
        let done = if courier.is_some() {
            tr("Kuryer tayinlandi", "Курьер назначен", "Courier assigned")
        } else {
            tr("Kuryer olib tashlandi", "Курьер снят", "Courier removed")
        };
        self.board_call(id, move |t| t.assign_courier(id, courier, address.as_deref()), done);
    }

    /// Puts an order from the board on the ticket; a draft being built is
    /// set aside and comes back when this order is done.
    pub(super) fn open_order_in_ticket(&self, order: &Order) {
        let mut s = self.s.borrow_mut();
        if s.ticket.is_draft() && !s.ticket.is_empty() {
            let ticket = std::mem::replace(&mut s.ticket, Ticket::new(order.order_type));
            let member = s.member.take();
            let gifts = std::mem::take(&mut s.pending_gift_codes);
            let no = s.page_no;
            s.pages.push(Parked { ticket, member, gifts, no });
        }
        let mut t = Ticket::new(order.order_type);
        t.sync_from(order);
        s.ticket = t;
        s.member = None;
        s.selected = None;
        s.fresh = None;
        s.discount = None;
    }
}

/// The active orders plus the latest ones, each once.
fn load(till: &Till) -> Result<Vec<Order>, ApiError> {
    let active = till.orders(&OrderQuery { statuses: vec!["OPEN", "PREPARING", "READY"], page: 1, per_page: 100, ..Default::default() })?.0;
    // Every unpaid order, however old: the shift cannot close while one is
    // left, so the cashier must be able to find it.
    let unpaid = till.orders(&OrderQuery { payment_status: Some("UNPAID"), page: 1, per_page: 100, ..Default::default() })?.0;
    let recent = till.orders(&OrderQuery { page: 1, per_page: 60, ..Default::default() })?.0;
    let mut seen: HashSet<i64> = HashSet::new();
    let mut all = Vec::new();
    for o in active.into_iter().chain(unpaid).chain(recent) {
        if seen.insert(o.id) {
            all.push(o);
        }
    }
    Ok(all)
}

/// The board's main action for an order. A paid order that is cooking has
/// none for a cashier: the kitchen screen marks it ready. A cashier's
/// "Ready" took it off the kitchen's screen before it was cooked. A manager
/// keeps it, for a day the kitchen screen is down.
/// An order's detail panel on the board.
fn order_detail(order: &Order, methods: &[alpha_pos_core::model::PaymentMethod]) -> OrderDetail {
    let label_of = |code: &str| methods.iter().find(|m| m.code == code).map_or(code.to_string(), |m| m.label.clone());
    let subtotal: Money = order.items.iter().map(|i| i.price * i.quantity).sum();
    let discount = subtotal - order.total_amount;
    let ready = order.items.iter().filter(|i| i.is_ready).count();
    let created = order.created_at.as_deref().and_then(time::parse);
    OrderDetail {
        id: order.id as i32,
        number: order.number().into(),
        status: status_key(order.status).into(),
        status_label: status_label(order.status),
        origin: origin_key(order.order_origin).into(),
        origin_label: origin_label(order.order_origin),
        kind: kind_index(order.order_type),
        kind_label: kind_label(order.order_type),
        paid: order.is_paid,
        priority: order.priority(),
        time: created.map(|t| when(t, matches!(order.status, OrderStatus::Open | OrderStatus::Preparing | OrderStatus::Ready))).unwrap_or_default().into(),
        cashier: order.cashier.as_ref().and_then(|c| c.name.clone()).unwrap_or_default().into(),
        customer: customer_of(order).into(),
        // The place people read, not the GPS line and the Maps link.
        address: {
            let (place, link) = crate::receipts::split_address(order.delivery_address.as_deref().unwrap_or(""));
            if place.is_empty() && link.is_some() { tr("Xaritada belgilangan joy", "Точка на карте", "The point on the map").to_string() } else { place }
        }
        .into(),
        note: order.description.clone().unwrap_or_default().into(),
        lines: ModelRc::new(VecModel::from(
            order
                .items
                .iter()
                .map(|i| DetailLine {
                    name: i.name().into(),
                    qty: i.quantity as i32,
                    unit: i.price.display().into(),
                    total: (i.price * i.quantity).display().into(),
                    // The unit price for several, and the dish's note either way.
                    detail: [
                        (i.quantity > 1).then(|| format!("{} × {}", i.quantity, i.price.display())),
                        i.detail.clone().map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ")
                    .into(),
                    kind: match i.smart_coin_kind() {
                        Some(alpha_pos_core::model::SmartCoinLine::Gift(_)) => "gift",
                        Some(alpha_pos_core::model::SmartCoinLine::Perk(_)) => "perk",
                        None => "",
                    }
                    .into(),
                    ready: i.is_ready,
                })
                .collect::<Vec<_>>(),
        )),
        subtotal: subtotal.display().into(),
        discount: if discount > Money::ZERO { (-discount).display().into() } else { "".into() },
        total: order.total_amount.display().into(),
        payments: ModelRc::new(VecModel::from(
            order
                .payments
                .iter()
                .map(|p| DetailPayment { label: label_of(&p.method).into(), amount: p.amount.display().into(), tone: method_tone(&p.method) })
                .collect::<Vec<_>>(),
        )),
        progress: if order.status == OrderStatus::Preparing && ready > 0 { format!("{ready}/{}", order.items.len()).into() } else { "".into() },
        courier: order
            .courier_assignment
            .as_ref()
            .map(|c| format!("{} · {}", c.name, courier_step(&c.step)))
            .or_else(|| order.delivery_person.as_ref().and_then(|d| d.name.clone()))
            .unwrap_or_default()
            .into(),
    }
}

/// The big button for what an order needs next: its key and its words.
fn primary_of(next: Option<Next>) -> (&'static str, SharedString) {
    match next {
        Some(Next::Accept) => ("accept", tr("Qabul qilish", "Принять", "Accept")),
        Some(Next::Pay) => ("pay", tr("Toʻlash", "Оплатить", "Pay")),
        Some(Next::Ready) => ("ready", tr("Tayyor", "Готов", "Ready")),
        Some(Next::Complete) => ("complete", tr("Berildi", "Выдан", "Handed over")),
        None => ("", SharedString::new()),
    }
}

/// The board as the till draws it, from the orders given (design review:
/// `--snapshot`): the active columns and `selected` open, as a manager sees it.
pub(crate) fn demo_board(ui: &AppWindow, orders: &[Order], selected: i64) {
    let o = ui.global::<Orders>();
    let rows: Vec<OrderRow> = orders.iter().map(|x| order_row(x, true, x.status == OrderStatus::Open)).collect();
    let col = |status: &str| ModelRc::new(VecModel::from(rows.iter().filter(|r| r.status == status).cloned().collect::<Vec<_>>()));
    o.set_col_new(col("open"));
    o.set_col_cooking(col("preparing"));
    o.set_col_ready(col("ready"));
    o.set_rows(ModelRc::new(VecModel::from(rows.clone())));
    o.set_board_mode(true);
    let online = orders.iter().filter(|x| matches!(x.order_origin, Origin::Telegram | Origin::Qr)).count();
    let unpaid = orders.iter().filter(|x| !x.is_paid).count();
    o.set_filters(ModelRc::new(VecModel::from(
        [
            with_count(&tr("Faol", "Активные", "Active"), orders.len()),
            with_count(&tr("Toʻlanmagan", "Не оплачены", "Unpaid"), unpaid),
            with_count(&tr("Onlayn", "Онлайн", "Online"), online),
            tr("Hammasi", "Все", "All").to_string(),
        ]
        .into_iter()
        .map(|l| SegmentItem { label: l.into(), icon: Default::default() })
        .collect::<Vec<_>>(),
    )));
    o.set_filter(0);
    o.set_selected(selected as i32);
    match orders.iter().find(|x| x.id == selected) {
        Some(order) => {
            o.set_detail(order_detail(order, &[]));
            let (primary, label) = primary_of(next_step(order, true));
            o.set_primary(primary.into());
            o.set_primary_label(label);
            o.set_can_edit(!order.is_paid && order.status == OrderStatus::Preparing);
            o.set_can_print(true);
            o.set_can_cancel(true);
            o.set_cancel_label(tr("Bekor qilish", "Отменить", "Cancel"));
            o.set_can_courier(order.order_type == OrderType::Delivery);
            o.set_has_detail(true);
        }
        None => o.set_has_detail(false),
    }
    o.set_loading(false);
}

fn next_step(order: &Order, manager: bool) -> Option<Next> {
    match order.status {
        OrderStatus::Cancelled | OrderStatus::Unknown => None,
        OrderStatus::Open => Some(Next::Accept),
        _ if !order.is_paid => Some(Next::Pay),
        OrderStatus::Preparing if manager => Some(Next::Ready),
        OrderStatus::Preparing => None,
        OrderStatus::Ready => Some(Next::Complete),
        OrderStatus::Completed => None,
    }
}

fn order_row(order: &Order, active: bool, fresh: bool) -> OrderRow {
    let created = order.created_at.as_deref().and_then(time::parse);
    OrderRow {
        id: order.id as i32,
        number: order.number().into(),
        time: created.map(time::hm).unwrap_or_default().into(),
        age: if active { created.map(|t| age(time::minutes_ago(t))).unwrap_or_default() } else { String::new() }.into(),
        origin: origin_key(order.order_origin).into(),
        origin_label: origin_label(order.order_origin),
        kind: kind_index(order.order_type),
        kind_label: kind_label(order.order_type),
        status: status_key(order.status).into(),
        status_label: status_label(order.status),
        paid: order.is_paid,
        total: order.total_amount.display().into(),
        summary: summary(order).into(),
        customer: customer_of(order).into(),
        priority: order.priority(),
        fresh,
        late: match created.filter(|_| active).map(time::minutes_ago) {
            Some(m) if m >= 20 => 2,
            Some(m) if m >= 10 => 1,
            _ => 0,
        },
    }
}

/// "Burger ×2, Cola 0.5, Fri" — short enough for one line.
fn summary(order: &Order) -> String {
    let mut parts: Vec<String> = Vec::new();
    for item in order.items.iter().filter(|i| i.smart_coin_kind().is_none()) {
        parts.push(if item.quantity > 1 { format!("{} ×{}", item.name(), item.quantity) } else { item.name() });
    }
    let gifts = order.items.iter().filter(|i| i.smart_coin_kind().is_some()).count();
    if gifts > 0 {
        parts.push(format!("🎁 {gifts}"));
    }
    parts.join(", ")
}

/// The customer as the board shows them. A delivery's phone is shown in full:
/// the cashier or the courier calls it. Others stay masked.
fn customer_of(order: &Order) -> String {
    let phone = order.phone_number.as_deref().or(order.customer.as_ref().and_then(|c| c.phone.as_deref())).filter(|p| !p.is_empty());
    let name = order.customer.as_ref().and_then(|c| c.name.as_deref()).map(str::trim).filter(|n| !n.is_empty());
    let shown = |p: &str| if order.order_type == OrderType::Delivery { crate::receipts::pretty_phone(p) } else { mask_phone(p) };
    match (name, phone) {
        (Some(n), Some(p)) => format!("{n} · {}", shown(p)),
        (Some(n), None) => n.to_string(),
        (None, Some(p)) => shown(p),
        (None, None) => String::new(),
    }
}

fn with_count(label: &str, n: usize) -> String {
    if n > 0 { format!("{label} · {n}") } else { label.to_string() }
}

/// "hozir", "6 daq", "1 soat 5 daq".
/// "6 daq oldin", or "hozirgina" (just now) under a minute.
pub(super) fn ago(minutes: i64) -> String {
    if minutes < 1 {
        return tr("hozirgina", "только что", "just now").to_string();
    }
    format!("{} {}", age(minutes), tr("oldin", "назад", "ago"))
}

pub(super) fn age(minutes: i64) -> String {
    if minutes < 1 {
        return tr("hozir", "сейчас", "now").to_string();
    }
    let (h, m) = (minutes / 60, minutes % 60);
    let (hs, ms) = (tr("soat", "ч", "h"), tr("daq", "мин", "min"));
    match (h, m) {
        (0, m) => format!("{m} {ms}"),
        (h, 0) => format!("{h} {hs}"),
        (h, m) => format!("{h} {hs} {m} {ms}"),
    }
}

/// "12:40 · 6 daq oldin" today, "10.11.2026 · 12:40" before.
fn when(t: i64, show_age: bool) -> String {
    if !time::same_day(t, time::now()) {
        return format!("{} · {}", time::dmy(t), time::hm(t));
    }
    let minutes = time::minutes_ago(t);
    if show_age && minutes >= 1 {
        format!("{} · {} {}", time::hm(t), age(minutes), tr("oldin", "назад", "ago"))
    } else if show_age {
        format!("{} · {}", time::hm(t), age(0))
    } else {
        time::hm(t)
    }
}

fn reasons() -> Vec<SharedString> {
    vec![
        tr("Mijoz voz kechdi", "Клиент отказался", "Customer changed their mind"),
        tr("Xato kiritildi", "Ошибка ввода", "Entered by mistake"),
        tr("Mahsulot tugadi", "Блюдо закончилось", "Out of stock"),
        tr("Uzoq kutish", "Долгое ожидание", "Waited too long"),
        tr("Sifat shikoyati", "Жалоба на качество", "Quality complaint"),
        tr("Boshqa sabab", "Другая причина", "Other reason"),
    ]
}

fn courier_step(step: &str) -> SharedString {
    match step {
        "ASSIGNED" => tr("Tayinlandi", "Назначен", "Assigned"),
        "READY" => tr("Olib ketishni kutmoqda", "Ждёт выдачи", "Waiting to pick up"),
        "PICKED_UP" => tr("Olib ketdi", "Забрал", "Picked up"),
        "ON_WAY" => tr("Yoʻlda", "В пути", "On the way"),
        "DELIVERED" => tr("Yetkazildi", "Доставлен", "Delivered"),
        other => other.into(),
    }
}

pub(super) fn status_key(s: OrderStatus) -> &'static str {
    match s {
        OrderStatus::Open => "open",
        OrderStatus::Preparing => "preparing",
        OrderStatus::Ready => "ready",
        OrderStatus::Completed => "completed",
        OrderStatus::Cancelled => "cancelled",
        OrderStatus::Unknown => "",
    }
}

pub(super) fn status_label(s: OrderStatus) -> SharedString {
    match s {
        OrderStatus::Open => tr("Yangi", "Новый", "New"),
        OrderStatus::Preparing => tr("Tayyorlanmoqda", "Готовится", "Preparing"),
        OrderStatus::Ready => tr("Tayyor", "Готов", "Ready"),
        OrderStatus::Completed => tr("Berildi", "Выдан", "Done"),
        OrderStatus::Cancelled => tr("Bekor qilingan", "Отменён", "Cancelled"),
        OrderStatus::Unknown => SharedString::new(),
    }
}

pub(super) fn origin_key(o: Origin) -> &'static str {
    match o {
        Origin::Telegram => "telegram",
        Origin::Qr => "qr",
        _ => "pos",
    }
}

pub(super) fn origin_label(o: Origin) -> SharedString {
    match o {
        Origin::Telegram => "Telegram".into(),
        Origin::Qr => "QR".into(),
        _ => tr("Kassa", "Касса", "Till"),
    }
}

pub(super) fn kind_index(t: OrderType) -> i32 {
    match t {
        OrderType::Hall => 0,
        OrderType::Pickup => 1,
        OrderType::Delivery => 2,
    }
}

pub(super) fn kind_label(t: OrderType) -> SharedString {
    crate::i18n::order_type_label(t)
}
