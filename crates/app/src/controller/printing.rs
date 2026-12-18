//! Printing jobs: the customer receipt, the bill, kitchen tickets, the shift
//! report, the cash drawer and the queue of online (Telegram) orders the
//! till hands this PC. Every job runs on the print lane, so a slow or
//! missing printer never holds up the till; problems become a plain toast.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use alpha_pos_api::ApiError;
use alpha_pos_core::Money;
use alpha_pos_core::model::{Order, OrderItem, OrderStatus, PaymentMethod};
use alpha_pos_core::ticket::LineKind;
use alpha_pos_print::{Doc, ErrorKind, Gray, Job, PrintError};
use slint::{ComponentHandle, TimerMode};

use super::App;
use crate::config::{self, PrinterSetup, ReceiptDesign, ReceiptWhen};
use crate::i18n::tr;
use crate::receipts::{self, Context};
use crate::worker::{Lane, spawn};
use crate::{AppWindow, OrderState, Payment};

/// The cafe's logo, as the old till printed it on every receipt (the brand
/// kit's, crates/app/src/brand.rs); a logo.png in the settings folder
/// replaces it.
const BUILT_IN_LOGO: &[u8] = crate::brand::RECEIPT_LOGO;

/// What printing keeps between jobs.
#[derive(Default)]
pub(super) struct PrintState {
    /// The logo, read once from `logo.png` in the settings folder.
    logo: Option<Option<Gray>>,
    /// The online-order queue is being drained right now.
    pub(super) claiming: Cell<bool>,
    /// The change of the last payment, for a reprint from the done screen.
    last_change: Option<Money>,
    /// Online print jobs printed here (claim tokens), and orders printed
    /// whose acknowledgement did not reach the till: offered again, they are
    /// acknowledged without printing a second receipt.
    online_printed: HashSet<String>,
    online_unacked: HashSet<i64>,
    /// Online orders that could not be read, and how often.
    online_unreadable: HashMap<i64, u32>,
    /// Online orders printed in the current round, for one toast.
    online_round: usize,
    /// Orders whose receipt printed by itself, and the total it showed.
    receipts_done: HashMap<i64, Money>,
    /// The last receipt printed by hand, and when (double taps).
    last_by_hand: Option<(i64, std::time::Instant)>,
    /// Telegram orders whose receipt printed while they still waited for
    /// Accept (a till server before 1.0.50 queues them at once): the kitchen
    /// gets them when they are accepted, never before.
    pub(super) kitchen_on_accept: HashSet<i64>,
}

/// One step of draining the online print queue.
enum QueueStep {
    /// Nothing is waiting.
    Empty,
    /// Printed; `acked` says whether the till heard it.
    Printed { order: Box<Order>, token: String, acked: bool },
    /// Printed before (its acknowledgement was lost): acknowledged now.
    Acked,
    /// The order could not be read; handed back to the queue.
    Unreadable(i64),
    /// The order could not be read three times: taken off the queue, to be
    /// printed by hand from the board.
    GaveUp(i64),
    /// The printer failed; the job went back to the queue.
    PrinterFailed(PrintError),
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let pay = ui.global::<Payment>();
    on!(app, pay, on_print, |app| app.print_paid_receipt());
    let order = ui.global::<OrderState>();
    on!(app, order, on_print_bill, |app| app.print_bill());

    // Online orders also arrive while the socket is down: ask now and then.
    let weak = Rc::downgrade(app);
    app.print_tick.start(TimerMode::Repeated, Duration::from_secs(45), move || {
        if let Some(app) = weak.upgrade() {
            app.print_online_orders();
        }
    });
}

/// Everything a receipt needs, owned, so it can travel to the print lane.
pub(super) struct Sheet {
    design: ReceiptDesign,
    methods: Vec<PaymentMethod>,
    logo: Option<Gray>,
}

impl Sheet {
    pub(super) fn context(&self, change: Option<Money>, member: bool) -> Context<'_> {
        Context { design: &self.design, methods: &self.methods, logo: self.logo.as_ref(), change, member }
    }
}

impl App {
    pub(super) fn printers_for(&self, wanted: impl Fn(&PrinterSetup) -> bool) -> Vec<PrinterSetup> {
        self.settings.borrow().printers.iter().filter(|p| wanted(p)).cloned().collect()
    }

    pub(super) fn sheet(&self) -> Sheet {
        let logo = {
            let mut st = self.print.borrow_mut();
            st.logo
                .get_or_insert_with(|| {
                    std::fs::read(config::dir().join("logo.png")).ok().and_then(|b| Gray::from_png(&b).ok()).or_else(|| Gray::from_png(BUILT_IN_LOGO).ok())
                })
                .clone()
        };
        Sheet { design: self.settings.borrow().receipt.clone(), methods: self.s.borrow().methods.clone(), logo }
    }

    /// Whether a logo prints (the cafe's own logo.png, or the built-in one).
    pub(super) fn has_logo(&self) -> bool {
        self.sheet().logo.is_some()
    }

    /// Whether the cafe put its own logo.png in the settings folder.
    pub(super) fn own_logo(&self) -> bool {
        config::dir().join("logo.png").is_file()
    }

    /// Prints `doc` on `setup` in the background. A failure is shown unless
    /// `quiet`; `done` hears the result either way.
    pub(super) fn print_on(self: &Rc<Self>, setup: PrinterSetup, doc: Doc, job: Job, quiet: bool, done: impl FnOnce(&Rc<App>, bool) + 'static) {
        let weak = Rc::downgrade(self);
        let name = setup.name.clone();
        let started = std::time::Instant::now();
        spawn(
            Lane::Print,
            move || setup.printer.print(&doc, &job),
            move |res: Result<(), PrintError>| {
                let Some(app) = weak.upgrade() else { return };
                let ok = res.is_ok();
                match &res {
                    Ok(()) => {
                        log::info!("printed on {name} ({} ms)", started.elapsed().as_millis())
                    }
                    Err(e) => log::warn!("printer {name}: {e}"),
                }
                if let Err(e) = res
                    && !quiet
                {
                    app.toast(&format!("{name}: {}", print_problem(&e)), "bad");
                }
                done(&app, ok);
            },
        );
    }

    /// The customer receipt of `order` on every receipt printer. `by_hand`:
    /// the cashier asked, so a missing printer is worth saying.
    pub(super) fn print_receipt(self: &Rc<Self>, order: &Order, by_hand: bool) {
        self.print_receipt_with(order, None, false, by_hand);
    }

    fn print_receipt_with(self: &Rc<Self>, order: &Order, change: Option<Money>, open_drawer: bool, by_hand: bool) {
        // A double tap on Print prints once.
        if by_hand {
            let mut st = self.print.borrow_mut();
            let now = std::time::Instant::now();
            if st.last_by_hand.is_some_and(|(id, at)| id == order.id && now.duration_since(at) < Duration::from_secs(2)) {
                return;
            }
            st.last_by_hand = Some((order.id, now));
        }
        let printers = self.printers_for(|p| p.receipts);
        if printers.is_empty() {
            if by_hand {
                self.no_printer();
            }
            if open_drawer {
                self.open_drawer(true);
            }
            return;
        }
        let member = order.phone_number.as_deref().is_some_and(|p| !p.is_empty());
        let sheet = self.sheet();
        let doc = receipts::receipt(order, &sheet.context(change, member));
        let mut drawer_done = false;
        for mut setup in printers {
            setup.printer.profile.font_scale *= sheet.design.scale;
            let job = Job { copies: setup.copies.max(1), open_drawer: open_drawer && setup.drawer, ..Job::default() };
            drawer_done |= job.open_drawer;
            self.print_on(setup, doc.clone(), job, false, |_, _| {});
        }
        if open_drawer && !drawer_done {
            self.open_drawer(true);
        }
    }

    /// Whether these dishes are only drinks or other ready products: as in
    /// Smart POS, such an order never prints a receipt by itself.
    fn all_ready(&self, products: impl IntoIterator<Item = i64>) -> bool {
        let s = self.s.borrow();
        let Some(menu) = s.menu.as_ref() else { return false };
        let mut any = false;
        let all = products.into_iter().all(|id| {
            any = true;
            menu.product(id).is_some_and(|p| p.is_instant)
        });
        any && all
    }

    /// A new order on the till: its receipt, when its type prints on sending.
    pub(super) fn print_on_send(self: &Rc<Self>, order: &Order) {
        if self.settings.borrow().print_rules.receipt.get(order.order_type) != ReceiptWhen::Sent {
            return;
        }
        if self.all_ready(order.items.iter().filter(|i| i.smart_coin_kind().is_none()).filter_map(|i| i.product())) {
            return;
        }
        self.remember_receipt(order.id, order.total_amount);
        self.print_receipt(order, false);
    }

    /// Which orders already got a receipt by themselves, and for what total.
    fn remember_receipt(&self, order_id: i64, total: Money) {
        let mut st = self.print.borrow_mut();
        if st.receipts_done.len() > 300 {
            st.receipts_done.clear();
        }
        st.receipts_done.insert(order_id, total);
    }

    /// Right after a payment: the receipt and the drawer for cash. The
    /// receipt prints unless the order's type prints only by hand, it is
    /// only ready products, or it already got this very receipt when it was
    /// sent. So a type changed after sending prints once, a takeaway that
    /// missed its moment still gets one, and a discount at the till prints
    /// the final bill.
    pub(super) fn after_payment(self: &Rc<Self>, order_id: i64, change: Money, cash: bool) {
        self.print.borrow_mut().last_change = Some(change);
        let rules = self.settings.borrow().print_rules.clone();
        let drawer = cash && rules.drawer_on_cash;
        let (kind, dishes) = {
            let s = self.s.borrow();
            (s.ticket.order_type, s.ticket.lines.iter().filter(|l| matches!(l.kind, LineKind::Normal)).map(|l| l.product_id).collect::<Vec<_>>())
        };
        if rules.receipt.get(kind) == ReceiptWhen::Never || self.all_ready(dishes) {
            if drawer {
                self.open_drawer(true);
            }
            return;
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.order(order_id),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(order) => {
                        let printed = app.print.borrow().receipts_done.get(&order_id) == Some(&order.total_amount);
                        if printed {
                            if drawer {
                                app.open_drawer(true);
                            }
                        } else {
                            app.remember_receipt(order_id, order.total_amount);
                            app.print_receipt_with(&order, Some(change), drawer, false);
                        }
                    }
                    Err(e) => {
                        log::warn!("the receipt after payment was not printed: {e}");
                        app.toast(
                            &tr(
                                "Chek chiqmadi: buyurtmani oʻqib boʻlmadi — buyurtmalar roʻyxatidan chop eting",
                                "Чек не напечатан: заказ не прочитан — напечатайте его из списка заказов",
                                "No receipt: the order could not be read; print it from the orders board",
                            ),
                            "bad",
                        );
                        if drawer {
                            app.open_drawer(true);
                        }
                    }
                }
            },
        );
    }

    /// "Print" on the paid screen.
    fn print_paid_receipt(self: &Rc<Self>) {
        let Some(order_id) = self.s.borrow().ticket.order_id else {
            return;
        };
        let change = self.print.borrow().last_change;
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.order(order_id),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(order) => app.print_receipt_with(&order, change, false, true),
                    Err(e) => app.fail(&e),
                }
            },
        );
    }

    /// The bill of the ticket on screen (before payment).
    fn print_bill(self: &Rc<Self>) {
        let order_id = self.s.borrow().ticket.order_id;
        match order_id {
            Some(id) => {
                let till = self.till();
                let weak = Rc::downgrade(self);
                spawn(
                    Lane::Side,
                    move || till.order(id),
                    move |res| {
                        let Some(app) = weak.upgrade() else { return };
                        match res {
                            Ok(order) => app.print_receipt(&order, true),
                            Err(e) => app.fail(&e),
                        }
                    },
                );
            }
            None => {
                let draft = self.draft_as_order();
                if !draft.items.is_empty() {
                    self.print_receipt(&draft, true);
                }
            }
        }
    }

    /// The draft on the ticket as an (unsaved, unpaid) order, for its bill.
    fn draft_as_order(&self) -> Order {
        let s = self.s.borrow();
        let t = &s.ticket;
        let name = s.user.as_ref().map(|u| format!("{} {}", u.first_name, u.last_name).trim().to_string());
        Order {
            display_id: Some(serde_json::json!("—")),
            order_type: t.order_type,
            status: OrderStatus::Preparing,
            phone_number: t.phone.clone(),
            total_amount: t.total(),
            items: t
                .lines
                .iter()
                .map(|l| OrderItem { product_id: Some(l.product_id), product_name: Some(l.name.clone()), quantity: l.qty, price: l.unit, ..Default::default() })
                .collect(),
            cashier: name.map(|n| alpha_pos_core::model::Ref { id: None, name: Some(n), phone: None }),
            ..Default::default()
        }
    }

    /// Kitchen tickets for an order that just went to the kitchen: each
    /// kitchen printer gets the dishes of its categories.
    pub(super) fn print_kitchen(self: &Rc<Self>, order: &Order) {
        self.print_kitchen_doc(order, false);
    }

    /// A Telegram order held back from the kitchen until Accept (see
    /// `kitchen_on_accept`) moved on, maybe accepted at another till: its
    /// kitchen ticket prints here, where its receipt printed. Cancelled, it
    /// never goes to the kitchen.
    pub(super) fn kitchen_after_accept(self: &Rc<Self>, id: i64, status: &str) {
        if !self.print.borrow().kitchen_on_accept.contains(&id) {
            return;
        }
        let status = status.to_ascii_uppercase();
        if status.is_empty() || status == "OPEN" {
            return;
        }
        self.print.borrow_mut().kitchen_on_accept.remove(&id);
        if status == "CANCELLED" || status == "CANCELED" {
            return;
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.order(id),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(order) => app.print_kitchen(&order),
                    Err(e) => log::warn!("the kitchen ticket of accepted Telegram order id {id} could not be read: {e}"),
                }
            },
        );
    }

    /// A kitchen ticket for `qty` of `product` added to an order the kitchen
    /// already has.
    pub(super) fn print_kitchen_added(self: &Rc<Self>, order: &Order, product: i64, qty: i64) {
        let mut delta = order.clone();
        delta.items.retain(|i| i.product() == Some(product) && i.smart_coin_kind().is_none());
        delta.items.truncate(1);
        let Some(item) = delta.items.first_mut() else {
            return;
        };
        item.quantity = qty;
        // The note of the whole order was on the first ticket already.
        delta.description = None;
        self.print_kitchen_doc(&delta, true);
    }

    fn print_kitchen_doc(self: &Rc<Self>, order: &Order, added: bool) {
        if !self.settings.borrow().print_rules.kitchen_on_send {
            return;
        }
        for setup in self.printers_for(|p| p.kitchen) {
            let doc = {
                let s = self.s.borrow();
                let category_of = |item: &OrderItem| {
                    item.category_id.or_else(|| item.product().and_then(|id| s.menu.as_ref().and_then(|m| m.product(id)).and_then(|p| p.category_id)))
                };
                let wanted = |item: &OrderItem| setup.categories.is_empty() || category_of(item).is_some_and(|c| setup.categories.contains(&c));
                // A printer that also prints receipts is not a kitchen station.
                let station = if setup.receipts { "" } else { setup.name.as_str() };
                receipts::kitchen(order, station, &wanted, added)
            };
            if let Some(doc) = doc {
                let job = Job { copies: setup.copies.max(1), beep: setup.printer.profile.beep, ..Job::default() };
                self.print_on(setup, doc, job, false, |_, _| {});
            }
        }
    }

    /// The shift report on every receipt printer.
    pub(super) fn print_shift_report(self: &Rc<Self>) {
        let printers = self.printers_for(|p| p.receipts);
        if printers.is_empty() {
            self.no_printer();
            return;
        }
        let Some(doc) = self.shift_report() else {
            return;
        };
        for setup in printers {
            self.print_on(setup, doc.clone(), Job::default(), false, |app, ok| {
                if ok {
                    app.toast(&tr("Hisobot chop etildi", "Отчёт напечатан", "Report printed"), "good");
                }
            });
        }
    }

    /// Opens the cash drawer through the printer it hangs on.
    pub(super) fn open_drawer(self: &Rc<Self>, quiet: bool) {
        let Some(setup) = self.printers_for(|p| p.drawer).into_iter().next() else {
            if !quiet {
                self.toast(&tr("Pul qutisi hech qaysi printerga ulanmagan", "Денежный ящик не привязан к принтеру", "No printer has the cash drawer"), "bad");
            }
            return;
        };
        let weak = Rc::downgrade(self);
        let name = setup.name.clone();
        spawn(
            Lane::Print,
            move || setup.printer.open_drawer(),
            move |res| {
                if let Err(e) = &res {
                    log::warn!("cash drawer on {name}: {e}");
                }
                if let (Some(app), Err(e)) = (weak.upgrade(), res) {
                    app.toast(&format!("{name}: {}", print_problem(&e)), "bad");
                }
            },
        );
    }

    /// Takes the online orders the till queued for printing, one at a time:
    /// claim, print, acknowledge, then its kitchen ticket, before the next
    /// one is claimed. A failure stops the round; the job stays on the queue.
    pub(super) fn print_online_orders(self: &Rc<Self>) {
        if self.s.borrow().user.is_none() || !self.settings.borrow().print_rules.online_orders {
            return;
        }
        if self.printers_for(|p| p.receipts).is_empty() {
            return;
        }
        if self.print.borrow().claiming.replace(true) {
            return;
        }
        self.print.borrow_mut().online_round = 0;
        self.print_next_online(0);
    }

    fn print_next_online(self: &Rc<Self>, step: usize) {
        let Some(mut setup) = self.printers_for(|p| p.receipts).into_iter().next() else {
            self.end_online_round();
            return;
        };
        // At most ten in a row; the next live event or tick takes the rest.
        if step >= 10 {
            self.end_online_round();
            return;
        }
        setup.printer.profile.font_scale *= self.settings.borrow().receipt.scale;
        let till = self.till();
        let sheet = self.sheet();
        let (printed, unacked, unreadable) = {
            let st = self.print.borrow();
            (st.online_printed.clone(), st.online_unacked.clone(), st.online_unreadable.clone())
        };
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Print,
            move || -> Result<QueueStep, ApiError> {
                let claimed = till.claim_print_job()?;
                let Some(job) = claimed.get("job").filter(|j| !j.is_null()) else {
                    return Ok(QueueStep::Empty);
                };
                let Some(token) = job.get("claim_token").and_then(|t| t.as_str()).map(str::to_string) else {
                    return Ok(QueueStep::Empty);
                };
                let order_id = job.get("order").and_then(|o| o.get("id")).and_then(|v| v.as_i64()).unwrap_or(0);
                // Printed already, but the till did not hear it: just say so.
                if printed.contains(&token) || unacked.contains(&order_id) {
                    till.ack_print_job(&token)?;
                    return Ok(QueueStep::Acked);
                }
                let order = serde_json::from_value::<Order>(job.get("order").cloned().unwrap_or_default())
                    .ok()
                    .or_else(|| (order_id > 0).then(|| till.order(order_id).ok()).flatten());
                let Some(order) = order else {
                    if unreadable.get(&order_id).copied().unwrap_or(0) >= 2 {
                        // Never block the queue: the cashier prints it by hand.
                        till.ack_print_job(&token)?;
                        return Ok(QueueStep::GaveUp(order_id));
                    }
                    let _ = till.fail_print_job(&token, "unreadable order");
                    return Ok(QueueStep::Unreadable(order_id));
                };
                let member = order.phone_number.as_deref().is_some_and(|p| !p.is_empty());
                let doc = receipts::online_receipt(&order, &sheet.context(None, member));
                match setup.printer.print(&doc, &Job { copies: setup.copies.max(1), ..Job::default() }) {
                    Ok(()) => {
                        let acked = till.ack_print_job(&token).is_ok();
                        Ok(QueueStep::Printed { order: Box::new(order), token, acked })
                    }
                    Err(e) => {
                        let _ = till.fail_print_job(&token, &e.to_string());
                        Ok(QueueStep::PrinterFailed(e))
                    }
                }
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(QueueStep::Empty) => app.end_online_round(),
                    Ok(QueueStep::Printed { order, token, acked }) => {
                        log::info!("online order #{} printed{}", order.number(), if acked { "" } else { " (the till did not hear it yet)" });
                        {
                            let mut st = app.print.borrow_mut();
                            if st.online_printed.len() > 500 {
                                st.online_printed.clear();
                            }
                            st.online_printed.insert(token);
                            if acked {
                                st.online_unacked.remove(&order.id);
                            } else {
                                st.online_unacked.insert(order.id);
                            }
                            st.online_round += 1;
                        }
                        // The kitchen cooks it too, once it is confirmed.
                        if order.status == OrderStatus::Open {
                            log::info!("online order #{} waits for Accept: its kitchen ticket prints then", order.number());
                            let mut st = app.print.borrow_mut();
                            if st.kitchen_on_accept.len() > 500 {
                                st.kitchen_on_accept.clear();
                            }
                            st.kitchen_on_accept.insert(order.id);
                        } else {
                            app.print_kitchen(&order);
                        }
                        if acked {
                            app.print_next_online(step + 1);
                        } else {
                            app.end_online_round();
                        }
                    }
                    Ok(QueueStep::Acked) => app.print_next_online(step + 1),
                    Ok(QueueStep::Unreadable(id)) => {
                        *app.print.borrow_mut().online_unreadable.entry(id).or_default() += 1;
                        log::warn!("online order id {id} could not be read for printing");
                        app.end_online_round();
                    }
                    Ok(QueueStep::GaveUp(id)) => {
                        log::warn!("online order id {id} could not be read three times: taken off the print queue");
                        app.toast(
                            &format!(
                                "{} (id {id})",
                                tr(
                                    "Telegram buyurtmasini chop etib boʻlmadi — buyurtmalar roʻyxatidan chop eting",
                                    "Заказ из Telegram не напечатан — напечатайте его из списка заказов",
                                    "A Telegram order could not be printed: print it from the orders board"
                                )
                            ),
                            "bad",
                        );
                        app.print_next_online(step + 1);
                    }
                    Ok(QueueStep::PrinterFailed(e)) => {
                        app.toast(&format!("Telegram: {}", print_problem(&e)), "bad");
                        app.end_online_round();
                    }
                    Err(e) => {
                        if !e.is_network() {
                            app.fail(&e);
                        }
                        app.end_online_round();
                    }
                }
            },
        );
    }

    fn end_online_round(&self) {
        let printed = std::mem::take(&mut self.print.borrow_mut().online_round);
        self.print.borrow().claiming.set(false);
        // The new-order toast says more than "printed"; the receipt shows itself.
        let ui = self.ui();
        let toast = ui.global::<crate::Toast>();
        let new_order = tr("Yangi buyurtma", "Новый заказ", "New order");
        let telling_new = toast.get_shown() && toast.get_text().starts_with(new_order.as_str());
        if printed > 0 && !telling_new {
            self.toast(&format!("{} · {printed}", tr("Telegram buyurtmalar chop etildi", "Напечатаны заказы из Telegram", "Telegram orders printed")), "good");
        }
    }

    pub(super) fn no_printer(&self) {
        self.toast(
            &tr("Printer sozlanmagan — Sozlamalar → Printerlar", "Принтер не настроен — Настройки → Принтеры", "No printer set up: Settings → Printers"),
            "bad",
        );
    }
}

/// A printer problem in plain words.
pub(super) fn print_problem(e: &PrintError) -> String {
    match e.kind() {
        ErrorKind::NotFound => {
            tr("printer topilmadi — ulanganini tekshiring", "принтер не найден — проверьте подключение", "printer not found: check that it is connected")
        }
        ErrorKind::Unreachable => tr(
            "printer javob bermayapti — yoqilganini va kabelini tekshiring",
            "принтер не отвечает — проверьте питание и кабель",
            "the printer does not answer: check its power and cable",
        ),
        ErrorKind::Timeout => tr("printer javob bermadi (vaqt tugadi)", "принтер не ответил вовремя", "the printer took too long to answer"),
        ErrorKind::Busy => {
            tr("printer band — birozdan keyin qayta urining", "принтер занят — попробуйте чуть позже", "the printer is busy: try again in a moment")
        }
        ErrorKind::Unsupported => {
            tr("bu ulanish bu kompyuterda ishlamaydi", "этот способ подключения здесь не работает", "this connection does not work on this computer")
        }
        _ => return e.to_string(),
    }
    .to_string()
}
