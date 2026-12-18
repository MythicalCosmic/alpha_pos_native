//! The kitchen screen: the till's cook queue as tickets, priority (⚡) app
//! orders first, then oldest first. A tap marks a dish ready; "Ready" bumps
//! the whole order. Taps show at once and are confirmed by the till; a
//! refused tap is rolled back by the next read.

use crate::errors::Say;
use std::rc::Rc;
use std::time::Duration;

use std::collections::HashMap;

use alpha_pos_api::{ApiError, OrderQuery};
use alpha_pos_core::model::{ChefOrder, Order, OrderType, Origin};
use alpha_pos_core::time;
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc, SharedString, TimerMode, VecModel};

use super::App;
use super::orders::{ago, kind_index, kind_label, origin_label};
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, DishTotal, KitchenColumn, KitchenItem, KitchenTicket, KitchenView, Nav, Screen, Session};

#[derive(Default)]
pub(super) struct KitchenState {
    orders: Vec<ChefOrder>,
    /// Each queued order's type, source and cashier (the queue lacks them).
    info: HashMap<i64, (OrderType, Origin, String)>,
    /// Each queued order's number as the order list has it: a Telegram
    /// order's is its customer's, from its note (the queue has the till's).
    numbers: HashMap<i64, String>,
    /// The last hour's ready orders, newest first.
    ready: Vec<Order>,
    loading: bool,
    again: bool,
    /// Orders already on the screen (a new one beeps); None before the first read.
    seen: Option<std::collections::HashSet<i64>>,
    /// The cooking tickets as shown, in order (keys 1–9 pick from the page).
    shown: Vec<i64>,
    /// When a failed read last said so (the 3 s re-read must not toast each time).
    failed_at: i64,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let k = ui.global::<KitchenView>();
    on!(app, k, on_item_tap, |app, order, item| app.kitchen_item(order as i64, item as i64));
    on!(app, k, on_bump, |app, order| app.kitchen_bump(order as i64));
    on!(app, k, on_reopen, |app, order| app.kitchen_reopen(order as i64));
    on!(app, k, on_refresh, |app| app.refresh_kitchen());
    on!(app, k, on_relayout, |app| app.render_kitchen());
    on!(app, k, on_set_cols, |app, n| app.kitchen_set_cols(n));
    k.set_cols_choice(app.settings.borrow().kitchen_cols as i32);
    {
        let weak = Rc::downgrade(app);
        k.on_key(move |text| weak.upgrade().is_some_and(|app| app.kitchen_key(&text)));
    }

    // The tickets' clocks run by the second (drawn from what is already read).
    let weak = Rc::downgrade(app);
    app.kitchen_clock.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        if let Some(app) = weak.upgrade()
            && app.ui().global::<Nav>().get_screen() == Screen::Kitchen
        {
            app.render_kitchen();
        }
    });
    // Smart POS's kitchen re-read every 3 seconds besides its live feed, so
    // a new order shows within moments even when an event is missed (it was
    // 20 s here, and orders took up to 40 s to show). A slow read is not
    // stacked: the next tick waits for it.
    let weak = Rc::downgrade(app);
    app.kitchen_tick.start(TimerMode::Repeated, Duration::from_secs(3), move || {
        if let Some(app) = weak.upgrade()
            && app.ui().global::<Nav>().get_screen() == Screen::Kitchen
            && !app.kitchen.borrow().loading
        {
            app.refresh_kitchen();
        }
    });
}

/// How long an order has been cooking, as a running clock: "4:07", "1:12:30".
fn clock(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

impl App {
    pub(super) fn is_kitchen(&self) -> bool {
        self.settings.borrow().role == "kitchen"
    }

    /// The signed-in person is an operator (call-centre staff): delivery
    /// orders only, and only online and delivery orders on the board.
    pub(super) fn is_operator(&self) -> bool {
        self.s.borrow().user.as_ref().is_some_and(|u| u.role == alpha_pos_core::model::Role::Operator)
    }

    /// The screen this PC opens on after sign-in.
    pub(super) fn home_screen(&self) -> Screen {
        let chef = self.s.borrow().user.as_ref().is_some_and(|u| u.role == alpha_pos_core::model::Role::Chef);
        if self.is_kitchen() || chef { Screen::Kitchen } else { Screen::Order }
    }

    pub(super) fn refresh_kitchen(self: &Rc<Self>) {
        if self.s.borrow().user.is_none() {
            return;
        }
        {
            let mut k = self.kitchen.borrow_mut();
            if k.loading {
                k.again = true;
                return;
            }
            k.loading = true;
        }
        let ui = self.ui();
        // The spinner only before the first read: an empty kitchen must not flash every 3 s.
        ui.global::<KitchenView>().set_loading(self.kitchen.borrow().seen.is_none());
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || -> Result<_, ApiError> {
                let queue = till.chef_display()?;
                // The queue has no order type or source: the order list has.
                // Both reads are extras: the queue still shows without them.
                let cooking = till
                    .orders(&OrderQuery { statuses: vec!["OPEN", "PREPARING"], page: 1, per_page: 100, ..Default::default() })
                    .map(|r| r.0)
                    .unwrap_or_default();
                let ready = till.orders(&OrderQuery { statuses: vec!["READY"], page: 1, per_page: 40, ..Default::default() }).map(|r| r.0).unwrap_or_default();
                Ok((queue, cooking, ready))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let again = {
                    let mut k = app.kitchen.borrow_mut();
                    k.loading = false;
                    std::mem::take(&mut k.again)
                };
                let ui = app.ui();
                let view = ui.global::<KitchenView>();
                view.set_loading(false);
                match res {
                    Ok((orders, cooking, ready)) => {
                        view.set_problem(SharedString::new());
                        let fresh = {
                            let mut k = app.kitchen.borrow_mut();
                            let ids: std::collections::HashSet<i64> = orders.iter().map(|o| o.id).collect();
                            let fresh = k.seen.as_ref().is_some_and(|seen| ids.iter().any(|id| !seen.contains(id)));
                            k.seen = Some(ids);
                            k.orders = orders;
                            for o in cooking.iter().chain(ready.iter()) {
                                k.info.insert(o.id, (o.order_type, o.order_origin, cashier_name(o)));
                                k.numbers.insert(o.id, o.number());
                            }
                            if k.numbers.len() > 2000 {
                                k.numbers.clear();
                            }
                            // Ready within the last hour, newest first.
                            let now = time::now();
                            let when = |o: &Order| o.ready_at.as_deref().or(o.created_at.as_deref()).and_then(time::parse);
                            let mut recent: Vec<Order> = ready.into_iter().filter(|o| when(o).is_some_and(|t| now - t < 3600)).collect();
                            recent.sort_by_key(|o| std::cmp::Reverse(when(o).unwrap_or(0)));
                            recent.truncate(20);
                            k.ready = recent;
                            fresh
                        };
                        let (on, level) = {
                            let s = app.settings.borrow();
                            (s.sounds && s.sound_kitchen, s.sound_volume as usize)
                        };
                        if fresh && on {
                            crate::sound::kitchen(level);
                        }
                        app.render_kitchen();
                    }
                    // A till server from before chefs could work the kitchen.
                    Err(ApiError::Refused { status: 403, .. }) => view.set_problem(tr(
                        "Bu kassa serveri oshpaz hisobiga oshxona navbatini bermaydi. Kassa serverini yangilang yoki hozircha menejer hisobi bilan kiring.",
                        "Этот сервер кассы не даёт повару очередь кухни. Обновите сервер кассы или пока войдите как менеджер.",
                        "This till server does not give chefs the kitchen queue yet. Update the till server, or sign in as a manager for now.",
                    )),
                    Err(e) if app.kitchen.borrow().orders.is_empty() => view.set_problem(e.say().into()),
                    Err(e) => {
                        let now = time::now();
                        let quiet = !matches!(e, ApiError::Licence { .. } | ApiError::LoggedOut(_)) && {
                            let mut k = app.kitchen.borrow_mut();
                            let recent = now - k.failed_at < 30;
                            if !recent {
                                k.failed_at = now;
                            }
                            recent
                        };
                        if quiet {
                            log::info!("kitchen read failed: {}", e.say());
                        } else {
                            app.fail(&e);
                        }
                    }
                }
                if again {
                    app.refresh_kitchen();
                }
            },
        );
    }

    pub(super) fn refresh_kitchen_soon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.kitchen_soon.start(TimerMode::SingleShot, Duration::from_millis(400), move || {
            if let Some(app) = weak.upgrade() {
                app.refresh_kitchen();
            }
        });
    }

    fn render_kitchen(&self) {
        let ui = self.ui();
        let k = self.kitchen.borrow();
        let mut orders: Vec<&ChefOrder> = k.orders.iter().filter(|o| o.items.iter().any(|i| !i.is_ready) || o.items.is_empty()).collect();
        let created = |o: &ChefOrder| o.created_at.as_deref().and_then(time::parse).unwrap_or(o.id);
        orders.sort_by_key(|o| (!o.is_priority(), created(o)));
        let tickets: Vec<KitchenTicket> = orders
            .iter()
            .map(|o| {
                let secs = o.created_at.as_deref().and_then(time::parse).map_or(0, |t| (time::now() - t).max(0));
                let minutes = secs / 60;
                let ready = o.items.iter().filter(|i| i.is_ready).count();
                let (kind, origin, cashier) = k.info.get(&o.id).cloned().unwrap_or((OrderType::Hall, Origin::Pos, String::new()));
                // A note added after the order was sent sits in the order note
                // as "✎ Lavash: piyozsiz": it goes under that dish here.
                let description = o.description.clone().map(|d| d.trim_start_matches('⚡').trim().to_string()).unwrap_or_default();
                let (mut rest, dish_notes) = alpha_pos_core::ticket::split_dish_notes(&description);
                let mut placed = vec![false; dish_notes.len()];
                let mut items = Vec::with_capacity(o.items.len());
                for i in &o.items {
                    let mut detail = i.detail.clone().map(|d| d.trim_start_matches("Smart Coin ").to_string()).unwrap_or_default();
                    for (n, (dish, note)) in dish_notes.iter().enumerate() {
                        if *dish == i.product_name {
                            placed[n] = true;
                            detail = if detail.is_empty() { note.clone() } else { format!("{detail}, {note}") };
                        }
                    }
                    items.push(KitchenItem { id: i.id as i32, name: i.product_name.clone().into(), qty: i.quantity as i32, detail: detail.into(), ready: i.is_ready });
                }
                for (n, (dish, note)) in dish_notes.iter().enumerate() {
                    if !placed[n] {
                        rest.push(format!("✎ {dish}: {note}"));
                    }
                }
                KitchenTicket {
                    kind: kind_index(kind),
                    kind_label: kind_label(kind),
                    source: source(origin, &cashier),
                    done: false,
                    can_reopen: false,
                    id: o.id as i32,
                    number: k.numbers.get(&o.id).cloned().unwrap_or_else(|| o.number()).into(),
                    priority: o.is_priority(),
                    age: clock(secs).into(),
                    late: if minutes >= 20 {
                        2
                    } else if minutes >= 10 {
                        1
                    } else {
                        0
                    },
                    progress: if o.items.is_empty() { 0.0 } else { ready as f32 / o.items.len() as f32 },
                    items: ModelRc::new(VecModel::from(items)),
                    note: rest.join("\n").into(),
                }
            })
            .collect();
        let ready: Vec<KitchenTicket> = k
            .ready
            .iter()
            .map(|o| {
                let at = o.ready_at.as_deref().or(o.created_at.as_deref()).and_then(time::parse);
                KitchenTicket {
                    id: o.id as i32,
                    number: o.number().into(),
                    priority: false,
                    age: at.map(|t| ago(time::minutes_ago(t))).unwrap_or_default().into(),
                    late: 0,
                    progress: 1.0,
                    items: ModelRc::new(VecModel::from(
                        o.items
                            .iter()
                            .filter(|i| i.smart_coin_kind().is_none() || !i.price.is_zero())
                            .map(|i| KitchenItem {
                                id: i.id as i32,
                                name: i.name().into(),
                                qty: i.quantity as i32,
                                detail: i.detail.clone().unwrap_or_default().into(),
                                ready: true,
                            })
                            .collect::<Vec<_>>(),
                    )),
                    note: SharedString::new(),
                    kind: kind_index(o.order_type),
                    kind_label: kind_label(o.order_type),
                    source: source(o.order_origin, &cashier_name(o)),
                    done: true,
                    can_reopen: !o.is_paid,
                }
            })
            .collect();
        let totals: Vec<DishTotal> =
            dish_totals(orders.iter().flat_map(|o| o.items.iter().filter(|i| !i.is_ready).map(|i| (i.product_name.as_str(), i.quantity))), 12)
                .into_iter()
                .map(|(name, qty)| DishTotal { name: name.into(), qty: qty as i32 })
                .collect();
        let shown: Vec<i64> = orders.iter().map(|o| o.id).collect();
        let open = orders.len();
        drop(orders);
        drop(k);
        self.kitchen.borrow_mut().shown = shown;
        let view = ui.global::<KitchenView>();
        // Fewer tickets than before: stay on a page that has some.
        let per_page = view.get_page_size().max(1) as usize;
        let count = if view.get_tab() == 1 { ready.len() } else { tickets.len() };
        let last = count.saturating_sub(1) / per_page;
        if view.get_page() as usize > last {
            view.set_page(last as i32);
        }
        let cols = view.get_cols().max(1) as usize;
        view.set_columns(columns(&tickets, cols));
        view.set_ready_columns(columns(&ready, cols));
        view.set_waiting(tickets.len() as i32);
        view.set_tickets(ModelRc::new(VecModel::from(tickets)));
        view.set_ready(ModelRc::new(VecModel::from(ready)));
        view.set_totals(ModelRc::new(VecModel::from(totals)));
        ui.global::<Session>().set_open_orders(open as i32);
    }

    /// A key from a keyboard or a bump bar on the kitchen screen: 1–9 marks
    /// that ticket of the page ready, the arrows (and Page Up / Down) turn
    /// the page. True when the key was used.
    fn kitchen_key(self: &Rc<Self>, text: &str) -> bool {
        let ui = self.ui();
        if ui.global::<Nav>().get_screen() != Screen::Kitchen {
            return false;
        }
        let view = ui.global::<KitchenView>();
        let per_page = view.get_page_size().max(1) as usize;
        let count = if view.get_tab() == 1 { view.get_ready().row_count() } else { view.get_tickets().row_count() };
        let pages = count.div_ceil(per_page).max(1);
        let page = (view.get_page().max(0) as usize).min(pages - 1);
        let is = |k: Key| text == SharedString::from(k).as_str();
        if is(Key::RightArrow) || is(Key::PageDown) || is(Key::DownArrow) {
            view.set_page(((page + 1).min(pages - 1)) as i32);
            return true;
        }
        if is(Key::LeftArrow) || is(Key::PageUp) || is(Key::UpArrow) {
            view.set_page(page.saturating_sub(1) as i32);
            return true;
        }
        if is(Key::Home) {
            view.set_page(0);
            return true;
        }
        let Some(n) = text.chars().next().filter(|_| text.chars().count() == 1).and_then(|c| c.to_digit(10)).filter(|n| (1..=9).contains(n)) else {
            return false;
        };
        if view.get_tab() != 0 || n as usize > per_page {
            return false;
        }
        let id = self.kitchen.borrow().shown.get(page * per_page + n as usize - 1).copied();
        match id {
            Some(id) => {
                log::info!("kitchen: ticket {n} of page {} marked ready from the keyboard", page + 1);
                self.kitchen_bump(id);
                true
            }
            None => false,
        }
    }

    fn kitchen_item(self: &Rc<Self>, order: i64, item: i64) {
        let ready = {
            let mut k = self.kitchen.borrow_mut();
            let Some(it) = k.orders.iter_mut().find(|o| o.id == order).and_then(|o| o.items.iter_mut().find(|i| i.id == item)) else {
                return;
            };
            it.is_ready = !it.is_ready;
            it.is_ready
        };
        self.render_kitchen();
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || till.item_ready(order, item, ready),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if let Err(e) = res {
                    app.fail(&e);
                }
                app.refresh_kitchen_soon();
            },
        );
    }

    fn kitchen_bump(self: &Rc<Self>, order: i64) {
        self.kitchen.borrow_mut().orders.retain(|o| o.id != order);
        self.render_kitchen();
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || till.order_ready(order),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if let Err(e) = res {
                    app.fail(&e);
                }
                app.refresh_kitchen_soon();
            },
        );
    }

    /// A wrong bump: the order goes back to the cooks. The till reopens an
    /// unpaid ready order when one of its dishes is marked not ready.
    fn kitchen_reopen(self: &Rc<Self>, order: i64) {
        let found = self.kitchen.borrow().ready.iter().find(|o| o.id == order).cloned();
        let Some(o) = found else { return };
        if o.is_paid {
            self.toast(
                &tr("Toʻlangan buyurtma oshxonaga qaytmaydi", "Оплаченный заказ нельзя вернуть на кухню", "A paid order cannot go back to the kitchen"),
                "bad",
            );
            return;
        }
        // The dish marked ready last (any dish, when the till kept no times).
        let item = o.items.iter().filter(|i| i.ready_at.is_some()).max_by_key(|i| i.ready_at.clone()).or(o.items.first()).map(|i| i.id);
        let Some(item) = item else { return };
        self.kitchen.borrow_mut().ready.retain(|x| x.id != order);
        self.render_kitchen();
        log::info!("kitchen: order #{} back to cooking", o.number());
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || till.item_ready(order, item, false),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(_) => app.toast(&tr("Oshxonaga qaytarildi", "Возвращено на кухню", "Back to cooking"), "good"),
                    Err(e) => app.fail(&e),
                }
                app.refresh_kitchen_soon();
            },
        );
    }

    /// Settings changed what this PC is: show its screen.
    pub(super) fn show_role(self: &Rc<Self>) {
        let kitchen = self.is_kitchen();
        let ui = self.ui();
        ui.global::<Session>().set_kitchen_mode(kitchen);
        if self.s.borrow().user.is_some() && ui.global::<Nav>().get_screen() != Screen::Settings {
            self.go(self.home_screen());
        }
    }
}

/// "Telegram", "QR", or the cashier who took it.
fn source(origin: Origin, cashier: &str) -> SharedString {
    match origin {
        Origin::Telegram | Origin::Qr => origin_label(origin),
        _ => cashier.into(),
    }
}

fn cashier_name(o: &Order) -> String {
    o.cashier.as_ref().and_then(|c| c.name.clone()).unwrap_or_default()
}

/// The dishes still to cook across the open orders, the most first: the
/// cook makes them in batches. `top` of them at most.
fn dish_totals<'a>(items: impl Iterator<Item = (&'a str, i64)>, top: usize) -> Vec<(String, i64)> {
    let mut sum: HashMap<&str, i64> = HashMap::new();
    for (name, qty) in items {
        if !name.trim().is_empty() && qty > 0 {
            *sum.entry(name.trim()).or_default() += qty;
        }
    }
    let mut out: Vec<(String, i64)> = sum.into_iter().map(|(n, q)| (n.to_string(), q)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(top);
    out
}

#[cfg(test)]
mod tests {
    use super::dish_totals;

    #[test]
    fn dishes_to_cook_add_up_the_most_first() {
        let items = [("Hot dog combo", 2), ("Micco 0.5 l", 1), ("Hot dog combo", 3), (" ", 4), ("Lavash", 0), ("Micco 0.5 l", 1)];
        assert_eq!(dish_totals(items.into_iter(), 10), vec![("Hot dog combo".to_string(), 5), ("Micco 0.5 l".to_string(), 2)]);
        assert_eq!(dish_totals(items.into_iter(), 1).len(), 1);
    }
}

impl App {
    /// The chef picked how many columns the board has (3–6), or 0: by width.
    fn kitchen_set_cols(&self, n: i32) {
        let n = if (3..=6).contains(&n) { n as u8 } else { 0 };
        let saved = {
            let mut s = self.settings.borrow_mut();
            s.kitchen_cols = n;
            s.save()
        };
        if !saved {
            log::warn!("kitchen: the column choice could not be saved");
        }
        self.ui().global::<KitchenView>().set_cols_choice(n as i32);
    }
}

/// Smart POS's kitchen board: ticket i goes to column i % n, so the reading
/// order runs across the columns and every column packs its own tickets.
fn columns(tickets: &[KitchenTicket], n: usize) -> ModelRc<KitchenColumn> {
    let mut cols: Vec<Vec<KitchenTicket>> = vec![Vec::new(); n.max(1)];
    for (i, t) in tickets.iter().enumerate() {
        cols[i % n.max(1)].push(t.clone());
    }
    ModelRc::new(VecModel::from(cols.into_iter().map(|c| KitchenColumn { tickets: ModelRc::new(VecModel::from(c)) }).collect::<Vec<_>>()))
}
