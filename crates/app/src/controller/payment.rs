//! The pay sheet: methods, the amount being typed, split tenders, cash
//! change, discounts, and a payment that can be retried without ever
//! charging twice.

use crate::errors::Say;
use std::rc::Rc;
use std::time::Duration;

use alpha_pos_api::{ApiError, Tender};
use alpha_pos_core::Money;
use alpha_pos_core::model::Role;
use alpha_pos_core::tender::{CASH, Checkout, Problem, parse_percent, percent_text};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{App, method_tone};
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Icons, MethodData, OrderState, Payment, TenderData};

/// How a payment ended.
enum Settled {
    /// This try paid it (or the till said it is not paid).
    Now(bool),
    /// It was paid before; what the till recorded.
    Before(Vec<alpha_pos_core::model::PaymentLine>),
}

/// Whether the till recorded exactly these tender lines (in any order).
fn same_lines(recorded: &[alpha_pos_core::model::PaymentLine], sent: &[alpha_pos_core::tender::TenderLine]) -> bool {
    let mut a: Vec<(String, Money)> = recorded.iter().map(|l| (l.method.clone(), l.amount)).collect();
    let mut b: Vec<(String, Money)> = sent.iter().map(|l| (l.method.clone(), l.amount)).collect();
    a.sort();
    b.sort();
    a == b
}

/// The quick discount chips, in percent.
const PERCENTS: [&str; 4] = ["5", "10", "15", "20"];

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let order = ui.global::<OrderState>();
    on!(app, order, on_pay, |app| app.pay());

    let pay = ui.global::<Payment>();
    on!(app, pay, on_pick_method, |app, code| app.pay_pick(&code));
    on!(app, pay, on_key, |app, k| app.pay_key(&k));
    on!(app, pay, on_quick_amount, |app, i| app.pay_quick(i as usize));
    on!(app, pay, on_add_tender, |app| app.pay_split());
    on!(app, pay, on_remove_tender, |app, i| app.pay_remove(i as usize));
    on!(app, pay, on_apply_discount, |app, code| app.apply_discount(&code));
    on!(app, pay, on_remove_discount, |app| app.remove_discount());
    on!(app, pay, on_set_percent, |app, text| app.set_percent(&text));
    on!(app, pay, on_ask_pin, |app| app.ask_discount_pin());
    on!(app, pay, on_pin_key, |app, k| app.discount_pin_key(&k));
    on!(app, pay, on_close_pin, |app| {
        app.s.borrow_mut().discount_pin.clear();
        let ui = app.ui();
        let pay = ui.global::<Payment>();
        pay.set_pin_open(false);
        pay.set_pin_length(0);
        pay.set_pin_wrong(false);
    });
    on!(app, pay, on_confirm, |app| app.confirm_payment());
    on!(app, pay, on_close, |app| app.close_payment());
    on!(app, pay, on_new_order, |app| app.finish_payment());
}

impl App {
    /// "Pay": a draft is created on the till first (it reaches the kitchen).
    fn pay(self: &Rc<Self>) {
        if self.s.borrow().ticket.is_empty() {
            return;
        }
        if let Some(why) = self.gift_rule_broken() {
            self.toast(&why, "bad");
            return;
        }
        if self.s.borrow().ticket.is_draft() {
            self.create_on_till(|app| app.open_payment());
        } else {
            self.open_payment();
        }
    }

    pub(super) fn open_payment(self: &Rc<Self>) {
        let (total, label, items) = {
            let s = self.s.borrow();
            let t = &s.ticket;
            (t.total(), t.number.clone().map(|n| format!("{} #{n}", tr("Buyurtma", "Заказ", "Order"))).unwrap_or_default(), t.units())
        };
        let first = {
            let s = self.s.borrow();
            s.methods.iter().find(|m| m.code == CASH).or(s.methods.first()).map_or(CASH.to_string(), |m| m.code.clone())
        };
        {
            let mut s = self.s.borrow_mut();
            s.checkout = Some(Checkout::new(total, &first));
            s.pay_key = None;
            s.pay_pct = 0;
            s.discount_unlocked = false;
            s.discount_pin.clear();
        }
        self.reset_split();
        let ui = self.ui();
        let icons = ui.global::<Icons>();
        let pay = ui.global::<Payment>();
        let methods: Vec<MethodData> = self
            .s
            .borrow()
            .methods
            .iter()
            .filter(|m| m.is_active || m.code == CASH)
            .map(|m| MethodData {
                code: m.code.clone().into(),
                label: m.label.clone().into(),
                tone: m.color.as_deref().and_then(crate::theme::parse_hex).unwrap_or_else(|| method_tone(&m.code)),
                icon: match m.code.as_str() {
                    CASH => icons.get_banknote(),
                    "PAYME" => icons.get_smartphone(),
                    _ => icons.get_credit_card(),
                },
            })
            .collect();
        pay.set_methods(ModelRc::new(VecModel::from(methods)));
        pay.set_order_label(label.into());
        pay.set_items(items as i32);
        pay.set_done(false);
        pay.set_error("".into());
        pay.set_busy(false);
        pay.set_pin_open(false);
        pay.set_percent_options(ModelRc::new(VecModel::from(PERCENTS.iter().map(|p| SharedString::from(*p)).collect::<Vec<_>>())));
        self.render_discount_mode();
        self.render_payment();
        pay.set_open(true);
    }

    /// Who may discount here (as Smart POS): nobody without the role
    /// permission; managers always; cashiers when this PC allows it, after
    /// the PIN.
    fn discount_mode(&self) -> &'static str {
        let s = self.s.borrow();
        let Some(user) = s.user.as_ref() else {
            return "blocked";
        };
        if !user.can("discount.apply") {
            return "blocked";
        }
        if matches!(user.role, Role::Manager | Role::Admin) || s.discount_unlocked {
            return "open";
        }
        let policy = &self.settings.borrow().discounts;
        if policy.cashier_allowed && policy.has_pin() { "pin" } else { "blocked" }
    }

    fn render_discount_mode(&self) {
        let mode = self.discount_mode();
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        pay.set_discount_mode(mode.into());
        pay.set_can_discount(mode == "open");
    }

    /// The bill after the code discount (on the till) and the percent.
    fn due(&self) -> Money {
        let s = self.s.borrow();
        s.ticket.total().after_discount(s.pay_pct)
    }

    /// A percent chip or the typed percent; empty takes it off.
    fn set_percent(&self, text: &str) {
        if self.discount_mode() != "open" {
            return;
        }
        let pct = if text.trim().is_empty() {
            0
        } else {
            match parse_percent(text) {
                Some(p) => p,
                None => {
                    self.ui().global::<Payment>().set_error(tr("Chegirma 0 dan 100 % gacha", "Скидка от 0 до 100 %", "A discount is 0 to 100 %"));
                    return;
                }
            }
        };
        self.s.borrow_mut().pay_pct = pct;
        let due = self.due();
        {
            let mut s = self.s.borrow_mut();
            if let Some(c) = s.checkout.as_mut() {
                c.retotal(due);
            }
            s.pay_key = None;
        }
        self.reshare_after_change();
        self.render_payment();
    }

    fn ask_discount_pin(&self) {
        if self.discount_mode() != "pin" {
            return;
        }
        self.s.borrow_mut().discount_pin.clear();
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        pay.set_pin_length(0);
        pay.set_pin_wrong(false);
        pay.set_pin_open(true);
    }

    fn discount_pin_key(&self, key: &str) {
        let pin = {
            let mut s = self.s.borrow_mut();
            match key {
                "back" => {
                    s.discount_pin.pop();
                }
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && s.discount_pin.len() < 4 => s.discount_pin.push_str(d),
                _ => {}
            }
            s.discount_pin.clone()
        };
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        pay.set_pin_length(pin.len() as i32);
        pay.set_pin_wrong(false);
        if pin.len() < 4 {
            return;
        }
        self.s.borrow_mut().discount_pin.clear();
        if self.settings.borrow().discounts.check(&pin) {
            log::info!("discount PIN accepted for this payment");
            self.s.borrow_mut().discount_unlocked = true;
            pay.set_pin_open(false);
            pay.set_pin_length(0);
            self.render_discount_mode();
        } else {
            log::warn!("wrong discount PIN");
            pay.set_pin_length(0);
            pay.set_pin_wrong(true);
        }
    }

    pub(super) fn render_payment(&self) {
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        let s = self.s.borrow();
        let Some(c) = s.checkout.as_ref() else { return };
        let label_of = |code: &str| crate::brand::method_name(code, &s.methods);
        let due = s.ticket.total().after_discount(s.pay_pct);
        pay.set_total(due.display().into());
        pay.set_subtotal(s.ticket.subtotal().display().into());
        let discount = s.ticket.subtotal() - s.ticket.total();
        pay.set_discount(if discount > Money::ZERO { (-discount).display().into() } else { "".into() });
        pay.set_discount_code(s.discount.as_ref().map(|d| d.1.clone()).unwrap_or_default().into());
        let cut = s.ticket.total() - due;
        pay.set_percent(if s.pay_pct > 0 { percent_text(s.pay_pct).into() } else { SharedString::new() });
        pay.set_percent_amount(if s.pay_pct > 0 { (-cut).display().into() } else { SharedString::new() });
        pay.set_method(c.method.clone().into());
        pay.set_entry(c.current().display().into());
        pay.set_entry_fresh(c.entry.is_none());
        pay.set_tenders(ModelRc::new(VecModel::from(
            c.lines
                .iter()
                .map(|l| TenderData { label: label_of(&l.method).into(), amount: l.amount.display().into(), tone: method_tone(&l.method) })
                .collect::<Vec<_>>(),
        )));
        pay.set_remaining(c.remaining().display().into());
        pay.set_left(c.left().display().into());
        pay.set_status(
            if c.total.is_zero() {
                ""
            } else if c.left() > Money::ZERO {
                "due"
            } else if c.change() > Money::ZERO {
                "change"
            } else if !c.lines.is_empty() || c.entry.is_some() {
                "ok"
            } else {
                ""
            }
            .into(),
        );
        pay.set_change(if c.change() > Money::ZERO { c.change().display().into() } else { "".into() });
        let set = self.settings.borrow().quick_cash.clone();
        let quick = c.quick_amounts_in(&set, crate::brand::cash_steps());
        pay.set_quick(ModelRc::new(VecModel::from(quick.into_iter().map(|m| SharedString::from(m.display())).collect::<Vec<_>>())));
        pay.set_can_confirm(c.can_confirm() || c.total.is_zero());
        pay.set_can_split(c.current() > Money::ZERO && c.current() < c.remaining());
        let hint = match c.problem() {
            Some(Problem::CardOverpay) => {
                tr("Karta bilan qolgan summadan koʻp toʻlab boʻlmaydi", "Картой нельзя оплатить больше остатка", "A card cannot pay more than is due")
                    .to_string()
            }
            _ => String::new(),
        };
        if !pay.get_busy() {
            pay.set_error(hint.into());
        }
        drop(s);
        self.render_split();
    }

    fn with_checkout(&self, f: impl FnOnce(&mut Checkout)) {
        if let Some(c) = self.s.borrow_mut().checkout.as_mut() {
            f(c);
        }
        self.render_payment();
    }

    fn pay_pick(&self, code: &str) {
        // One payment: Smart POS's calculator (a typed part goes to the tapped
        // method). A split bill keeps picking the guest's method.
        let split = self.split.borrow().active();
        self.with_checkout(|c| if split { c.pick(code) } else { c.tap(code) });
    }

    fn pay_key(&self, k: &str) {
        self.with_checkout(|c| c.key(k));
    }

    fn pay_quick(&self, i: usize) {
        self.with_checkout(|c| {
            let set = self.settings.borrow().quick_cash.clone();
            if let Some(m) = c.quick_amounts_in(&set, crate::brand::cash_steps()).get(i).copied() {
                c.set_entry(m);
            }
        });
    }

    fn pay_split(&self) {
        self.with_checkout(|c| {
            c.split();
        });
    }

    fn pay_remove(&self, i: usize) {
        self.with_checkout(|c| c.remove(i));
    }

    fn confirm_payment(self: &Rc<Self>) {
        // A split bill: every guest has paid their share; together they are
        // one payment.
        let split = {
            let sp = self.split.borrow();
            sp.active()
                .then(|| (alpha_pos_core::split::settled(&sp.guests), alpha_pos_core::split::tenders(&sp.guests), alpha_pos_core::split::change(&sp.guests)))
        };
        if let Some((settled, _, _)) = &split
            && !settled
        {
            return;
        }
        let (order_id, tenders, key, zero, pct) = {
            let mut s = self.s.borrow_mut();
            let Some(order_id) = s.ticket.order_id else {
                return;
            };
            let Some(c) = s.checkout.as_ref() else { return };
            let due = s.ticket.total().after_discount(s.pay_pct);
            let zero = due.is_zero();
            if split.is_none() && !zero && !c.can_confirm() {
                return;
            }
            let tenders = match &split {
                Some((_, lines, _)) => lines.clone(),
                None => c.tenders(),
            };
            let pct = s.pay_pct;
            // A retry of the same lines and percent reuses the key, so the
            // till never takes the money twice.
            let key = match &s.pay_key {
                Some((k, lines, p)) if *lines == tenders && *p == pct => k.clone(),
                _ => alpha_pos_api::new_key(),
            };
            s.pay_key = Some((key.clone(), tenders.clone(), pct));
            (order_id, tenders, key, zero, pct)
        };
        let pct_text = (pct > 0).then(|| percent_text(pct));
        let change = match &split {
            Some((_, _, change)) => *change,
            None => self.s.borrow().checkout.as_ref().map_or(Money::ZERO, Checkout::change),
        };
        let cash = tenders.iter().any(|t| t.method == CASH);
        let mut paid_with = if zero {
            "nothing to pay".to_string()
        } else {
            tenders.iter().map(|t| format!("{} {}", t.method, t.amount.display())).collect::<Vec<_>>().join(" + ")
        };
        if let Some(p) = &pct_text {
            paid_with.push_str(&format!(", discount {p}%"));
        }
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        pay.set_busy(true);
        pay.set_error("".into());
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            {
                let tenders = tenders.clone();
                move || {
                    let lines: Vec<Tender> = tenders.iter().map(|t| Tender { method: t.method.clone(), amount: t.amount }).collect();
                    let mut attempt = 0;
                    loop {
                        let res =
                            if zero { till.pay_zero(order_id, CASH, pct_text.as_deref(), &key) } else { till.pay(order_id, &lines, pct_text.as_deref(), &key) };
                        match res {
                            // The first attempt is still being processed on the till: wait and ask again.
                            Err(ref e @ ApiError::Refused { status: 409, .. }) if attempt < 6 && e.code() == Some("COMMAND_IN_PROGRESS") => {
                                attempt += 1;
                                std::thread::sleep(Duration::from_secs(5));
                            }
                            // Paid before: a lost answer to an earlier try, or
                            // another till. What the till recorded decides.
                            Err(ApiError::Refused { status: 400, ref message, .. }) if message.contains("already paid") => {
                                let order = till.order(order_id)?;
                                return Ok(if order.is_paid { Settled::Before(order.payments) } else { Settled::Now(false) });
                            }
                            other => return other.map(|p| Settled::Now(p.is_paid)),
                        }
                    }
                }
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let pay = ui.global::<Payment>();
                pay.set_busy(false);
                match res {
                    Ok(Settled::Now(true)) => {
                        let number = app.s.borrow().ticket.number.clone().unwrap_or_default();
                        log::info!("order #{number} (id {order_id}) paid: {paid_with}");
                        app.payment_done(change);
                        app.after_payment(order_id, change, cash);
                        app.display_paid(&number, change);
                    }
                    Ok(Settled::Before(recorded)) => {
                        let number = app.s.borrow().ticket.number.clone().unwrap_or_default();
                        if same_lines(&recorded, &tenders) {
                            // Our own earlier try went through; its answer was lost.
                            log::info!("order #{number} (id {order_id}) was paid by the earlier try: {paid_with}");
                            app.payment_done(change);
                            app.after_payment(order_id, change, cash);
                            app.display_paid(&number, change);
                        } else {
                            // Paid differently before: nothing was taken now.
                            let was = recorded.iter().map(|l| format!("{} {}", l.method, l.amount.display())).collect::<Vec<_>>().join(" + ");
                            log::warn!("order #{number} (id {order_id}) was already paid ({was}); this try ({paid_with}) took nothing");
                            app.payment_done(Money::ZERO);
                            app.after_payment(order_id, Money::ZERO, false);
                            app.display_paid(&number, Money::ZERO);
                            app.toast(
                                &format!(
                                    "{}: {was}",
                                    tr(
                                        "Bu buyurtma oldinroq toʻlangan, hozir hech narsa olinmadi",
                                        "Этот заказ уже был оплачен, сейчас ничего не списано",
                                        "This order was paid earlier; nothing was taken now"
                                    )
                                ),
                                "bad",
                            );
                        }
                    }
                    Ok(Settled::Now(false)) => {
                        log::warn!("order id {order_id}: the till did not accept the payment ({paid_with})");
                        pay.set_error(tr("Toʻlov qabul qilinmadi", "Оплата не принята", "The payment was not accepted"));
                    }
                    Err(e) => {
                        log::warn!("order id {order_id}: payment failed ({paid_with}): {e}");
                        // A refusal means the lines were wrong: the next try is a new request.
                        if !e.is_network() {
                            app.s.borrow_mut().pay_key = None;
                        }
                        if matches!(&e, ApiError::Refused { status: 422, message, .. } if message.starts_with("Short by")) {
                            app.reload_for_payment(order_id);
                            return;
                        }
                        let text = match &e {
                            ApiError::Network(_) => tr(
                                "Server javob bermadi. Qayta bosing — ikki marta yechilmaydi",
                                "Сервер не ответил. Нажмите ещё раз — дважды не спишется",
                                "No answer from the till. Tap again: it will not charge twice",
                            )
                            .to_string(),
                            other => other.say(),
                        };
                        pay.set_error(text.into());
                        if matches!(e, ApiError::LoggedOut(_)) {
                            app.fail(&e);
                        }
                    }
                }
            },
        );
    }

    fn payment_done(&self, change: Money) {
        let number = {
            let mut s = self.s.borrow_mut();
            s.ticket.paid = true;
            s.pay_key = None;
            s.ticket.number.clone().unwrap_or_default()
        };
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        pay.set_done_title(format!("{} · #{number}", tr("Toʻlandi", "Оплачено", "Paid")).into());
        pay.set_done_change(if change > Money::ZERO { change.display().into() } else { "".into() });
        let member = crate::brand::smart_coin() && self.s.borrow().member.is_some();
        pay.set_member_note(if member {
            tr("Smart Coin tangalari bir daqiqada qoʻshiladi", "Монеты Smart Coin начислятся в течение минуты", "Smart Coin coins arrive within a minute")
        } else {
            "".into()
        });
        pay.set_done(true);
    }

    fn finish_payment(self: &Rc<Self>) {
        let ui = self.ui();
        ui.global::<Payment>().set_open(false);
        {
            let mut s = self.s.borrow_mut();
            s.checkout = None;
            s.discount = None;
        }
        self.new_ticket();
        self.render_ticket();
        self.render_products();
        self.refresh_board();
    }

    fn close_payment(self: &Rc<Self>) {
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        if pay.get_busy() {
            return;
        }
        if pay.get_done() {
            self.finish_payment();
            return;
        }
        // Closed without paying: the order stays on the till, unpaid (pay
        // later), and the ticket lets go of it. Keeping it on the ticket made
        // the next customer's dishes land on this order and their payment pay
        // it. To change it, open it from the orders screen.
        pay.set_open(false);
        let number = {
            let mut s = self.s.borrow_mut();
            s.checkout = None;
            s.discount = None;
            s.pay_key = None;
            (!s.ticket.is_draft()).then(|| s.ticket.number.clone().unwrap_or_default())
        };
        self.new_ticket();
        self.render_ticket();
        self.render_products();
        if let Some(n) = number {
            self.toast(&format!("#{n} {}", tr("toʻlanmadi · «Toʻlanmagan» boʻlimida", "не оплачен · в «Не оплачены»", "not paid · under Unpaid")), "good");
        }
        self.refresh_board();
    }

    /// The till's total moved while the sheet was open (a dish added on
    /// another screen or till): take its figure and say so, instead of
    /// refusing the same short payment again and again.
    fn reload_for_payment(self: &Rc<Self>, order_id: i64) {
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || till.order(order_id),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let Ok(order) = res else { return };
                if app.s.borrow().ticket.order_id != Some(order_id) {
                    return;
                }
                app.order_changed_in_payment(&order);
                let total = app.due().display();
                app.ui().global::<Payment>().set_error(format!("{}: {total}", tr("Buyurtma oʻzgardi, yangi summa", "Заказ изменился, новая сумма", "The order changed; the new total is")).into());
            },
        );
    }

    fn apply_discount(self: &Rc<Self>, code: &str) {
        let code = code.trim().to_string();
        let Some(order_id) = self.s.borrow().ticket.order_id else {
            return;
        };
        if code.is_empty() {
            return;
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        self.ui().global::<Payment>().set_busy(true);
        spawn(
            Lane::Order,
            move || {
                // One field for both: a promo code, or else a secret word.
                let applied = match till.apply_discount(order_id, &code) {
                    Err(ApiError::Refused { status: 400 | 404 | 422, .. }) => till.secret_word(order_id, &code)?,
                    other => other?,
                };
                Ok::<_, ApiError>((applied, till.order(order_id)?, code))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                ui.global::<Payment>().set_busy(false);
                match res {
                    Ok((applied, order, code)) => {
                        app.s.borrow_mut().discount = applied.order_discount_id.map(|id| (id, applied.discount_code.unwrap_or(code)));
                        app.order_changed_in_payment(&order);
                    }
                    Err(e) => ui.global::<Payment>().set_error(e.say().into()),
                }
            },
        );
    }

    fn remove_discount(self: &Rc<Self>) {
        let (order_id, discount) = {
            let s = self.s.borrow();
            (s.ticket.order_id, s.discount.as_ref().map(|d| d.0))
        };
        let (Some(order_id), Some(discount)) = (order_id, discount) else {
            return;
        };
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || till.remove_discount(order_id, discount).and_then(|_| till.order(order_id)),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(order) => {
                        app.s.borrow_mut().discount = None;
                        app.order_changed_in_payment(&order);
                    }
                    Err(e) => app.ui().global::<Payment>().set_error(e.say().into()),
                }
            },
        );
    }

    /// A discount changed the total: the sheet starts over on the new amount
    /// and the next payment attempt is a new request.
    fn order_changed_in_payment(&self, order: &alpha_pos_core::model::Order) {
        {
            let mut s = self.s.borrow_mut();
            s.ticket.sync_from(order);
            let due = s.ticket.total().after_discount(s.pay_pct);
            if let Some(c) = s.checkout.as_mut() {
                c.retotal(due);
            }
            s.pay_key = None;
        }
        self.reshare_after_change();
        self.render_payment();
        self.render_ticket();
    }

    /// The bill changed under a split (a discount): the shares are new and
    /// the guests pay again.
    fn reshare_after_change(&self) {
        if self.split.borrow().active() {
            self.recompute_shares(true);
            let share = {
                let sp = self.split.borrow();
                sp.guests.get(sp.current).map(|g| g.share)
            };
            if let (Some(share), Some(c)) = (share, self.s.borrow_mut().checkout.as_mut()) {
                c.retotal(share);
            }
        }
    }
}
