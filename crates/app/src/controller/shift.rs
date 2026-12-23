//! The shift: live totals from the till, money paid out of the drawer, the
//! X report, and closing step by step:
//!
//! 1. Check: no unpaid orders of the shift (the till refuses to close with
//!    them), pay-outs recorded.
//! 2. Count: a blind count per payment method (a cashier never sees what the
//!    till expects before the shift is closed).
//! 3. Confirm: what was counted. Cash that does not match is counted again
//!    once; a difference that stays needs a note. The cashier's own PIN
//!    closes the shift.
//! 4. Closed: the difference, the Z report printed, sign out.

use crate::errors::Say;
use std::rc::Rc;

use alpha_pos_api::ApiError;
use alpha_pos_core::model::{Expense, ExpenseCategory, Recipient, Shift};
use alpha_pos_core::report::{self, Breakdown};
use alpha_pos_core::tender::CASH;
use alpha_pos_core::{Money, time};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use alpha_pos_print::Doc;

use super::orders::age;
use super::{App, method_tone};
use crate::i18n::tr;
use crate::receipts::{ReportKind, ShiftReport};
use crate::worker::{Lane, spawn};
use crate::{AppWindow, CountRow, ExpenseRow, Icons, MethodTotal, RecipientRow, Screen, ShiftView, StatTile};

/// Typing past this is a slip of the finger, not money.
const MAX_SUM: i64 = 99_999_999;
/// A cash count this close to what the till expects is right (coins):
/// 1 000 so'm, or a lira in Istanbul.
const SLACK: Money = crate::brand::CASH_SLACK;
/// Wrong PINs before the confirmation gives up.
const PIN_TRIES: u32 = 3;
/// Best sellers on the report.
const TOP: usize = 10;
/// A shift opened before this hour of the working day is from another day.
pub(super) const DAY_STARTS: i64 = 5;

#[derive(Default)]
pub(super) struct ShiftState {
    shift: Option<Shift>,
    /// A pay-out whose answer was lost (amount, comment): saving the same
    /// again first looks whether the till already has it.
    uncertain: Option<(i64, String)>,
    expenses: Vec<Expense>,
    categories: Vec<ExpenseCategory>,
    expense_sum: i64,
    expense_category: Option<usize>,
    /// Who got the money, and the search results to pick from.
    expense_to: Option<Recipient>,
    found: Vec<(Recipient, String)>,
    /// The blind count: (method code, label, what was counted).
    counts: Vec<(String, String, Option<i64>)>,
    count_pick: usize,
    /// Closing: 0 check, 1 count, 2 confirm, 3 closed.
    step: i32,
    /// Unpaid orders that keep the shift open (None: still looking).
    unpaid: Option<usize>,
    /// The cash the till expected when the count was made. Never shown to
    /// a cashier before the shift is closed.
    expected: Option<Money>,
    /// The counted cash does not match what the till expects.
    mismatch: bool,
    /// Times the cash was counted again because it did not match.
    recounts: u32,
    /// The cashier stands by a count that does not match.
    stood_by: bool,
    /// The PIN typed to confirm the close, and the wrong tries.
    confirm_pin: String,
    confirm_tries: u32,
    /// The closed shift's paid orders, worked out for the Z report.
    breakdown: Option<Breakdown>,
    /// The note written at close (kept for the report).
    note: String,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let v = ui.global::<ShiftView>();
    on!(app, v, on_refresh, |app| app.refresh_shift());
    on!(app, v, on_expense_ask, |app| app.expense_ask());
    on!(app, v, on_expense_key, |app, k| app.expense_key(&k));
    on!(app, v, on_expense_pick, |app, i| app.expense_pick(i as usize));
    on!(app, v, on_expense_save, |app| app.expense_save());
    on!(app, v, on_expense_close, |app| app.ui().global::<ShiftView>().set_expense_open(false));
    on!(app, v, on_expense_to_search, |app, q| app.expense_to_search(&q));
    on!(app, v, on_expense_to_pick, |app, i| app.expense_to_pick(i as usize));
    on!(app, v, on_add_category, |app, name| app.add_category(&name));
    on!(app, v, on_expense_to_clear, |app| {
        app.shift.borrow_mut().expense_to = None;
        app.ui().global::<ShiftView>().set_expense_to("".into());
    });
    on!(app, v, on_close_ask, |app| app.close_ask());
    on!(app, v, on_close_next, |app| app.close_next());
    on!(app, v, on_close_back, |app| app.close_back());
    on!(app, v, on_count_pick_row, |app, i| app.count_pick(i as usize));
    on!(app, v, on_count_key, |app, k| app.count_key(&k));
    on!(app, v, on_count_again, |app| app.count_again());
    on!(app, v, on_count_accept, |app| {
        app.shift.borrow_mut().stood_by = true;
        log::info!("shift close: the cashier stands by a cash count that does not match");
        app.render_close();
    });
    on!(app, v, on_confirm_key, |app, k| app.confirm_key(&k));
    on!(app, v, on_confirm_cancel, |app| app.confirm_cancel());
    on!(app, v, on_close_confirm, |app| app.close_now());
    on!(app, v, on_close_cancel, |app| app.close_cancel());
    on!(app, v, on_show_unpaid, |app| {
        app.ui().global::<ShiftView>().set_close_open(false);
        app.show_board_filter(1);
    });
    on!(app, v, on_print_report, |app| app.print_shift_report());
    on!(app, v, on_print_x, |app| app.print_x_report());
    on!(app, v, on_finish, |app| {
        app.ui().global::<ShiftView>().set_close_open(false);
        app.lock();
    });
    on!(app, v, on_stale_close, |app| {
        app.ui().global::<ShiftView>().set_stale_open(false);
        log::info!("closing a shift left open from an earlier day");
        app.go(Screen::Shift);
        app.close_ask();
    });
    on!(app, v, on_stale_continue, |app| {
        app.ui().global::<ShiftView>().set_stale_open(false);
        log::warn!("kept working in a shift left open from an earlier day");
    });
}

impl App {
    pub(super) fn refresh_shift(self: &Rc<Self>) {
        let ui = self.ui();
        ui.global::<ShiftView>().set_loading(self.shift.borrow().shift.is_none());
        let need_categories = self.shift.borrow().categories.is_empty();
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || -> Result<_, ApiError> {
                let Some(shift) = till.current_shift()? else {
                    return Ok(None);
                };
                // A list that cannot be read is said, not shown as empty.
                let mut problems = Vec::new();
                let expenses = till.expenses(shift.id).unwrap_or_else(|e| {
                    problems.push(e.say());
                    Vec::new()
                });
                let categories = if need_categories {
                    till.expense_categories().unwrap_or_else(|e| {
                        problems.push(e.say());
                        Vec::new()
                    })
                } else {
                    Vec::new()
                };
                Ok(Some((shift, expenses, categories, problems)))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                app.ui().global::<ShiftView>().set_loading(false);
                match res {
                    Ok(found) => {
                        if let Some((_, _, _, problems)) = found.as_ref()
                            && !problems.is_empty()
                        {
                            app.toast(
                                &format!("{}: {}", tr("Xarajatlar oʻqilmadi", "Расходы не загрузились", "Expenses could not be read"), problems.join(" · ")),
                                "bad",
                            );
                        }
                        {
                            let mut st = app.shift.borrow_mut();
                            match found {
                                Some((shift, expenses, categories, _)) => {
                                    st.shift = Some(shift);
                                    st.expenses = expenses;
                                    if !categories.is_empty() {
                                        st.categories = categories;
                                    }
                                }
                                None => {
                                    st.shift = None;
                                    st.expenses.clear();
                                }
                            }
                        }
                        app.render_shift();
                        if app.ui().global::<ShiftView>().get_close_open() {
                            app.render_close();
                        }
                    }
                    Err(e) => app.fail(&e),
                }
            },
        );
    }

    fn render_shift(&self) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        let icons = ui.global::<Icons>();
        let st = self.shift.borrow();
        let Some(shift) = st.shift.as_ref() else {
            v.set_open(false);
            return;
        };
        // Shift totals read in whole so'm (an average can carry tiyin); lira
        // keep their kuruş.
        let money = |m: Option<Money>| m.map_or_else(|| "—".to_string(), |m| crate::brand::shown(m).display());
        v.set_title(format!("{} #{}", tr("Smena", "Смена", "Shift"), shift.id).into());
        let started = shift.start_time.as_deref().and_then(time::parse);
        let who = shift.user.as_ref().and_then(|u| u.name.clone()).unwrap_or_default();
        let since = started.map(|t| {
            let (from, long) = (time::hm(t), age(time::minutes_ago(t)));
            match crate::i18n::language().as_str() {
                "ru" => format!("с {from} · {long}"),
                "en" => format!("since {from} · {long}"),
                "tr" => format!("{from} itibarıyla · {long}"),
                _ => format!("{from} dan beri · {long}"),
            }
        });
        v.set_since(since.clone().into_iter().chain((!who.is_empty()).then_some(who)).collect::<Vec<_>>().join(" · ").into());
        ui.global::<crate::Session>().set_shift_label(
            [Some(format!("{} #{}", tr("Smena", "Смена", "Shift"), shift.id)), since].into_iter().flatten().collect::<Vec<_>>().join(" · ").into(),
        );

        let accent = ui.global::<crate::Theme>().get_accent();
        let stats = vec![
            StatTile {
                label: tr("Tushum", "Выручка", "Revenue"),
                value: money(shift.total_revenue).into(),
                note: shift.items_sold.map(|n| format!("{n} {}", tr("ta taom sotildi", "блюд продано", "dishes sold"))).unwrap_or_default().into(),
                icon: icons.get_trending_up(),
                tone: accent,
            },
            StatTile {
                label: tr("Buyurtmalar", "Заказы", "Orders"),
                value: shift.total_orders.map_or("—".into(), |n| n.to_string()).into(),
                note: SharedString::new(),
                icon: icons.get_receipt_text(),
                tone: crate::theme::hex(0x2F6BDB),
            },
            StatTile {
                label: tr("Oʻrtacha chek", "Средний чек", "Average ticket"),
                value: money(shift.avg_ticket).into(),
                note: SharedString::new(),
                icon: icons.get_chart_column(),
                tone: crate::theme::hex(0x7A5AC8),
            },
            StatTile {
                label: tr("Bekor qilingan", "Отменено", "Cancelled"),
                value: shift.cancelled_count.map_or("—".into(), |n| n.to_string()).into(),
                note: shift.cancelled_amount.filter(|m| !m.is_zero()).map(|m| m.display()).unwrap_or_default().into(),
                icon: icons.get_circle_x(),
                tone: crate::theme::hex(0xD23B3B),
            },
        ];
        v.set_stats(ModelRc::new(VecModel::from(stats)));

        let mut parts = vec![
            (tr("Naqd", "Наличные", "Cash"), shift.cash_collected, CASH),
            (tr("Karta", "Карта", "Card"), shift.card_collected, "UZCARD"),
            ("Payme".into(), shift.payme_collected, "PAYME"),
        ];
        // Sultan Tandir takes cash and card only: no Payme line.
        if !crate::brand::PAYME {
            parts.retain(|p| p.2 != "PAYME");
        }
        let sum: i64 = parts.iter().map(|p| p.1.map_or(0, |m| m.tiyin())).sum();
        v.set_methods(ModelRc::new(VecModel::from(
            parts
                .iter()
                .map(|(label, amount, code)| MethodTotal {
                    label: label.clone(),
                    amount: money(*amount).into(),
                    share: if sum > 0 { amount.map_or(0, |m| m.tiyin()) as f32 / sum as f32 } else { 0.0 },
                    tone: method_tone(code),
                })
                .collect::<Vec<_>>(),
        )));
        v.set_expenses_total(shift.expenses_total.filter(|m| !m.is_zero()).map_or_else(|| "0".to_string(), |m| (-m).display()).into());
        v.set_expected_cash(money(shift.expected_cash).into());
        v.set_show_expected(self.can_manage());
        v.set_peak(shift.peak_hour.clone().unwrap_or_default().replace('-', "–").into());
        v.set_expenses(ModelRc::new(VecModel::from(
            // Newest first.
            {
                let mut list: Vec<&Expense> = st.expenses.iter().collect();
                list.sort_by_key(|e| std::cmp::Reverse(e.created_at.as_deref().and_then(time::parse).unwrap_or(e.id)));
                list
            }
            .into_iter()
            .map(|e| {
                let to = e.recipient_user.clone().or(e.recipient_supplier.clone());
                let note = [e.comment.clone().filter(|c| !c.trim().is_empty()), to].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                ExpenseRow {
                    amount: e.amount.display().into(),
                    title: e.category.clone().unwrap_or_else(|| tr("Xarajat", "Расход", "Expense").to_string()).into(),
                    note: note.into(),
                    time: e.created_at.as_deref().and_then(time::parse).map(time::hm).unwrap_or_default().into(),
                }
            })
            .collect::<Vec<_>>(),
        )));
        v.set_open(true);
    }

    // --- paying out of the drawer -----------------------------------------------

    fn expense_ask(&self) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        {
            let mut st = self.shift.borrow_mut();
            st.expense_sum = 0;
            st.expense_category = None;
            st.expense_to = None;
            st.found.clear();
            v.set_expense_categories(ModelRc::new(VecModel::from(st.categories.iter().map(|c| SharedString::from(c.name.as_str())).collect::<Vec<_>>())));
        }
        v.set_expense_amount("".into());
        v.set_expense_category(-1);
        v.set_expense_comment("".into());
        v.set_expense_error("".into());
        v.set_expense_to("".into());
        v.set_expense_to_query("".into());
        v.set_expense_to_found(ModelRc::default());
        v.set_can_add_category(self.can_manage());
        v.set_adding_category(false);
        v.set_new_category("".into());
        v.set_expense_open(true);
    }

    /// A new expense category, made on the spot by a manager, then picked.
    fn add_category(self: &Rc<Self>, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() || !self.can_manage() {
            return;
        }
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        v.set_busy(true);
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.add_expense_category(&name).and_then(|made| Ok((made, till.expense_categories()?))),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let v = ui.global::<ShiftView>();
                v.set_busy(false);
                match res {
                    Ok((made, all)) => {
                        log::info!("expense category added: {}", made.name);
                        let pick = all.iter().position(|c| c.id == made.id);
                        {
                            let mut st = app.shift.borrow_mut();
                            st.categories = all;
                            st.expense_category = pick;
                            v.set_expense_categories(ModelRc::new(VecModel::from(
                                st.categories.iter().map(|c| SharedString::from(c.name.as_str())).collect::<Vec<_>>(),
                            )));
                        }
                        v.set_expense_category(pick.map_or(-1, |i| i as i32));
                        v.set_adding_category(false);
                        v.set_new_category("".into());
                    }
                    Err(e) => v.set_expense_error(e.say().into()),
                }
            },
        );
    }

    fn expense_key(&self, k: &str) {
        let sum = {
            let mut st = self.shift.borrow_mut();
            st.expense_sum = keyed(st.expense_sum, k);
            st.expense_sum
        };
        self.ui().global::<ShiftView>().set_expense_amount(if sum > 0 { Money::from_sum(sum).display().into() } else { "".into() });
    }

    fn expense_pick(&self, i: usize) {
        let pick = {
            let mut st = self.shift.borrow_mut();
            st.expense_category = if st.expense_category == Some(i) { None } else { Some(i) };
            st.expense_category
        };
        self.ui().global::<ShiftView>().set_expense_category(pick.map_or(-1, |i| i as i32));
    }

    fn expense_save(self: &Rc<Self>) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        let (shift, amount, category, to) = {
            let st = self.shift.borrow();
            let Some(shift) = st.shift.as_ref().map(|s| s.id) else {
                return;
            };
            (shift, st.expense_sum, st.expense_category.and_then(|i| st.categories.get(i)).map(|c| c.id), st.expense_to)
        };
        if amount <= 0 {
            return;
        }
        // As Smart POS: every pay-out says what for and to whom.
        if category.is_none() || to.is_none() {
            v.set_expense_error(if category.is_none() {
                tr("Nima uchunligini tanlang", "Выберите, на что", "Pick what it was for")
            } else {
                tr("Kimga berilganini tanlang", "Выберите, кому выдано", "Pick who got the money")
            });
            return;
        }
        let comment = v.get_expense_comment().trim().to_string();
        let look_first = self.shift.borrow().uncertain.as_ref() == Some(&(amount, comment.clone()));
        v.set_busy(true);
        v.set_expense_error("".into());
        let till = self.till();
        let weak = Rc::downgrade(self);
        let tried = (amount, comment.clone());
        spawn(
            Lane::Order,
            move || {
                let wanted = Money::from_sum(amount);
                let since = alpha_pos_core::time::now() - 600;
                // Already on the till? (an earlier try whose answer was lost)
                let recorded = |till: &alpha_pos_api::Till| {
                    till.expenses(shift).ok().is_some_and(|list| {
                        list.iter().any(|x| {
                            x.amount == wanted
                                && x.comment.as_deref().unwrap_or("").trim() == comment.trim()
                                && x.created_at.as_deref().and_then(alpha_pos_core::time::parse).is_some_and(|t| t >= since)
                        })
                    })
                };
                if look_first && recorded(&till) {
                    return Ok(serde_json::Value::Null);
                }
                match till.add_expense(shift, wanted, category, &comment, to) {
                    Ok(v) => Ok(v),
                    // The pay-out may have reached the till before the answer
                    // was lost: look before the cashier saves it again.
                    Err(e) if e.is_network() && recorded(&till) => Ok(serde_json::Value::Null),
                    Err(e) => Err(e),
                }
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let v = ui.global::<ShiftView>();
                v.set_busy(false);
                match res {
                    Ok(_) => {
                        app.shift.borrow_mut().uncertain = None;
                        log::info!("pay-out {} from the drawer", Money::from_sum(amount).display());
                        v.set_expense_open(false);
                        app.toast(&format!("{} · {}", tr("Xarajat yozildi", "Расход записан", "Paid out"), Money::from_sum(amount).display()), "good");
                        app.refresh_shift();
                    }
                    Err(e) => {
                        if e.is_network() {
                            app.shift.borrow_mut().uncertain = Some(tried);
                        }
                        v.set_expense_error(e.say().into());
                    }
                }
            },
        );
    }

    /// Staff and suppliers whose name matches what is typed (two letters on).
    fn expense_to_search(self: &Rc<Self>, q: &str) {
        let q = q.trim().to_string();
        if q.chars().count() < 2 {
            self.shift.borrow_mut().found.clear();
            self.ui().global::<ShiftView>().set_expense_to_found(ModelRc::default());
            return;
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.expense_recipients(&q).map(|r| (q, r)),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let Ok((q, found)) = res else { return };
                // An older answer must not replace a newer search.
                if app.ui().global::<ShiftView>().get_expense_to_query().trim() != q {
                    return;
                }
                let mut list: Vec<(Recipient, String, String, bool)> = found
                    .users
                    .into_iter()
                    .map(|u| (Recipient::User(u.id), u.name, u.role.unwrap_or_default(), false))
                    .chain(found.suppliers.into_iter().map(|s| {
                        let note = s.balance.map(|b| b.display()).unwrap_or_default();
                        (Recipient::Supplier(s.id), s.name, note, true)
                    }))
                    .collect();
                // Staff and suppliers apart, four of each at most.
                let mut staff = 0;
                let mut suppliers = 0;
                list.retain(|(_, _, _, supplier)| {
                    let n = if *supplier { &mut suppliers } else { &mut staff };
                    *n += 1;
                    *n <= 4
                });
                let rows: Vec<RecipientRow> = list
                    .iter()
                    .map(|(_, name, note, supplier)| RecipientRow { name: name.clone().into(), note: note.clone().into(), supplier: *supplier })
                    .collect();
                app.shift.borrow_mut().found = list.into_iter().map(|(r, name, _, _)| (r, name)).collect();
                app.ui().global::<ShiftView>().set_expense_to_found(ModelRc::new(VecModel::from(rows)));
            },
        );
    }

    fn expense_to_pick(&self, i: usize) {
        let Some((to, name)) = self.shift.borrow().found.get(i).cloned() else {
            return;
        };
        self.shift.borrow_mut().expense_to = Some(to);
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        v.set_expense_to(name.into());
        v.set_expense_to_found(ModelRc::default());
    }

    // --- closing --------------------------------------------------------------

    pub(super) fn close_ask(self: &Rc<Self>) {
        {
            let mut st = self.shift.borrow_mut();
            st.step = 0;
            st.unpaid = None;
            st.expected = None;
            st.mismatch = false;
            st.recounts = 0;
            st.stood_by = false;
            st.counts.clear();
            st.count_pick = 0;
            st.confirm_pin.clear();
            st.confirm_tries = 0;
            st.breakdown = None;
            st.note.clear();
        }
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        v.set_close_note("".into());
        v.set_close_error("".into());
        v.set_close_blocked(false);
        v.set_confirm_open(false);
        self.render_close();
        v.set_close_open(true);
        self.check_before_close();
    }

    /// Reads the shift again, its pay-outs and the unpaid orders that would
    /// keep it open (the till's own rule: taken by the shift's cashier since
    /// it opened, with money still to pay).
    fn check_before_close(self: &Rc<Self>) {
        let till = self.till();
        let me = self.s.borrow().user.as_ref().map(|u| u.id);
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || -> Result<_, ApiError> {
                let Some(shift) = till.current_shift()? else {
                    return Ok(None);
                };
                let expenses = till.expenses(shift.id)?;
                let from = shift.start_time.as_deref().and_then(time::parse).unwrap_or(0);
                let cashier = shift.user.as_ref().and_then(|u| u.id).or(me);
                let unpaid = till
                    .shift_orders(cashier, from, false)?
                    .iter()
                    .filter(|o| o.total_amount > Money::ZERO && o.created_at.as_deref().and_then(time::parse).is_some_and(|t| t >= from))
                    .count();
                Ok(Some((shift, expenses, unpaid)))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(Some((shift, expenses, unpaid))) => {
                        {
                            let mut st = app.shift.borrow_mut();
                            st.shift = Some(shift);
                            st.expenses = expenses;
                            st.unpaid = Some(unpaid);
                        }
                        app.render_shift();
                        app.render_close();
                    }
                    Ok(None) => {
                        app.ui().global::<ShiftView>().set_close_open(false);
                        app.toast(&tr("Ochiq smena yoʻq", "Нет открытой смены", "There is no open shift"), "bad");
                        app.refresh_shift();
                    }
                    Err(e) => app.ui().global::<ShiftView>().set_close_error(e.say().into()),
                }
            },
        );
    }

    /// The sheet for the step the close is at.
    fn render_close(&self) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        let st = self.shift.borrow();
        v.set_close_step(st.step);
        v.set_unpaid(st.unpaid.map_or(-1, |n| n as i32));
        if let Some(shift) = st.shift.as_ref() {
            let who = shift.user.as_ref().and_then(|u| u.name.clone()).unwrap_or_default();
            let started = shift.start_time.as_deref().and_then(time::parse);
            let since = started.map(|t| format!("{} {} · {}", time::dmy(t), time::hm(t), age(time::minutes_ago(t)))).unwrap_or_default();
            v.set_close_title(format!("{} #{}", tr("Smena", "Смена", "Shift"), shift.id).into());
            v.set_close_since([who, since].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ").into());
            v.set_check_orders(
                format!("{} · {}", shift.total_orders.unwrap_or(0), shift.total_revenue.map_or_else(|| "—".to_string(), |m| m.display())).into(),
            );
        }
        let paid_out: Money = st.expenses.iter().map(|e| e.amount).sum();
        v.set_check_payouts(format!("{} · {}", st.expenses.len(), paid_out.display()).into());
        // The count, as entered.
        let counted: Vec<&(String, String, Option<i64>)> = st.counts.iter().filter(|c| c.2.is_some()).collect();
        let total: i64 = counted.iter().map(|c| c.2.unwrap_or(0)).sum();
        v.set_counted_total(Money::from_sum(total).display().into());
        let decided = st.recounts > 0 || st.stood_by;
        v.set_mismatch(st.mismatch);
        v.set_recounted(decided);
        v.set_note_required(st.mismatch && decided);
        v.set_confirm_length(st.confirm_pin.len() as i32);
        v.set_confirm_with_pin(self.s.borrow().session_pin.is_some());
        drop(st);
        self.render_counts();
    }

    fn render_counts(&self) {
        let st = self.shift.borrow();
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        v.set_counts(ModelRc::new(VecModel::from(
            st.counts
                .iter()
                .map(|(code, label, amount)| CountRow {
                    label: label.into(),
                    hint: count_hint(code),
                    amount: amount.map(|a| Money::from_sum(a).display()).unwrap_or_default().into(),
                    tone: method_tone(code),
                    entered: amount.is_some(),
                    required: code == CASH,
                })
                .collect::<Vec<_>>(),
        )));
        v.set_count_pick(st.count_pick as i32);
    }

    /// The rows of the blind count: cash first, then every method in use.
    fn count_rows(&self) -> Vec<(String, String, Option<i64>)> {
        let s = self.s.borrow();
        let mut methods: Vec<_> = s.methods.iter().filter(|m| m.is_active || m.code == CASH).collect();
        methods.sort_by_key(|m| (m.code != CASH, m.sort_order));
        let mut rows: Vec<_> = methods.iter().map(|m| (m.code.clone(), m.label.clone(), None)).collect();
        if !rows.iter().any(|r| r.0 == CASH) {
            rows.insert(0, (CASH.to_string(), tr("Naqd", "Наличные", "Cash").to_string(), None));
        }
        rows
    }

    fn close_next(self: &Rc<Self>) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        if v.get_busy() {
            return;
        }
        v.set_close_error("".into());
        let step = self.shift.borrow().step;
        match step {
            0 => {
                if self.shift.borrow().unpaid != Some(0) {
                    return;
                }
                let rows = self.count_rows();
                {
                    let mut st = self.shift.borrow_mut();
                    if st.counts.is_empty() {
                        st.counts = rows;
                    }
                    st.count_pick = 0;
                    st.step = 1;
                }
                self.render_close();
            }
            1 => {
                let cash = self.shift.borrow().counts.iter().find(|r| r.0 == CASH).and_then(|r| r.2);
                let Some(cash) = cash else {
                    v.set_close_error(tr(
                        "Avval kassadagi naqd pulni sanab kiriting",
                        "Сначала пересчитайте и введите наличные",
                        "Count the cash in the drawer first",
                    ));
                    return;
                };
                // What the till expects now (after the last sale), to see
                // whether the count matches. The cashier is not shown it.
                v.set_busy(true);
                let till = self.till();
                let weak = Rc::downgrade(self);
                spawn(
                    Lane::Side,
                    move || till.current_shift(),
                    move |res| {
                        let Some(app) = weak.upgrade() else { return };
                        let ui = app.ui();
                        let v = ui.global::<ShiftView>();
                        v.set_busy(false);
                        match res {
                            Ok(Some(shift)) => {
                                {
                                    let mut st = app.shift.borrow_mut();
                                    st.expected = shift.expected_cash;
                                    st.mismatch = report::cash_differs(Money::from_sum(cash), shift.expected_cash, SLACK);
                                    st.shift = Some(shift);
                                    st.step = 2;
                                }
                                app.render_close();
                            }
                            Ok(None) => {
                                v.set_close_open(false);
                                app.refresh_shift();
                            }
                            Err(e) => v.set_close_error(e.say().into()),
                        }
                    },
                );
            }
            2 => {
                let st = self.shift.borrow();
                if st.mismatch && st.recounts == 0 && !st.stood_by {
                    return; // count again, or stand by the count, first
                }
                let note_needed = st.mismatch && v.get_close_note().trim().is_empty();
                drop(st);
                if note_needed {
                    v.set_close_error(tr(
                        "Farq bor: nima boʻlganini izohda yozing",
                        "Есть разница: напишите в комментарии, что случилось",
                        "There is a difference: write what happened in the note",
                    ));
                    return;
                }
                {
                    let mut st = self.shift.borrow_mut();
                    st.confirm_pin.clear();
                    st.confirm_tries = 0;
                }
                v.set_confirm_error("".into());
                self.render_close();
                v.set_confirm_open(true);
            }
            _ => {}
        }
    }

    fn close_back(&self) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        if v.get_busy() {
            return;
        }
        v.set_close_error("".into());
        let step = self.shift.borrow().step;
        match step {
            0 => v.set_close_open(false),
            1 | 2 => {
                self.shift.borrow_mut().step = step - 1;
                self.render_close();
            }
            _ => {}
        }
    }

    /// The cash did not match: count it again, from zero.
    fn count_again(&self) {
        {
            let mut st = self.shift.borrow_mut();
            st.recounts += 1;
            st.stood_by = false;
            st.mismatch = false;
            if let Some(i) = st.counts.iter().position(|r| r.0 == CASH) {
                st.counts[i].2 = None;
                st.count_pick = i;
            }
            st.step = 1;
        }
        log::info!("shift close: the cash did not match, counting again");
        self.render_close();
    }

    fn count_pick(&self, i: usize) {
        self.shift.borrow_mut().count_pick = i;
        self.render_counts();
    }

    fn count_key(&self, k: &str) {
        {
            let mut st = self.shift.borrow_mut();
            let i = st.count_pick;
            let Some(row) = st.counts.get_mut(i) else {
                return;
            };
            let next = keyed(row.2.unwrap_or(0), k);
            // Clearing every digit means "not counted"; a typed 0 is a count.
            row.2 = if k == "back" && next == 0 { None } else { Some(next) };
        }
        self.ui().global::<ShiftView>().set_close_error("".into());
        self.render_close();
    }

    /// A key on the confirmation's PIN pad: the signed-in person's own PIN
    /// closes the shift.
    fn confirm_key(self: &Rc<Self>, k: &str) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        if v.get_busy() {
            return;
        }
        let length = self.settings.borrow().pin_length.max(4) as usize;
        let typed = {
            let mut st = self.shift.borrow_mut();
            match k {
                "back" => {
                    st.confirm_pin.pop();
                }
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && st.confirm_pin.len() < 12 => st.confirm_pin.push_str(d),
                _ => {}
            }
            st.confirm_pin.clone()
        };
        v.set_confirm_error("".into());
        v.set_confirm_length(typed.len() as i32);
        // Checked at the usual PIN length, or when ✓ is tapped (a shorter PIN).
        if typed.is_empty() || (typed.len() < length && k != "ok") {
            return;
        }
        if self.pin_matches(&typed) {
            self.shift.borrow_mut().confirm_pin.clear();
            self.close_now();
            return;
        }
        let tries = {
            let mut st = self.shift.borrow_mut();
            st.confirm_pin.clear();
            st.confirm_tries += 1;
            st.confirm_tries
        };
        v.set_confirm_length(0);
        log::warn!("shift close: a wrong PIN ({tries} of {PIN_TRIES})");
        if tries >= PIN_TRIES {
            v.set_confirm_open(false);
            v.set_close_error(tr(
                "PIN uch marta notoʻgʻri — smena yopilmadi",
                "PIN трижды неверный — смена не закрыта",
                "Wrong PIN three times: the shift was not closed",
            ));
        } else {
            v.set_confirm_error(tr("PIN notoʻgʻri", "Неверный PIN", "Wrong PIN"));
        }
    }

    fn confirm_cancel(&self) {
        if self.ui().global::<ShiftView>().get_busy() {
            return;
        }
        self.shift.borrow_mut().confirm_pin.clear();
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        v.set_confirm_length(0);
        v.set_confirm_open(false);
    }

    /// Closes the shift on the till with the count and the note.
    fn close_now(self: &Rc<Self>) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        if v.get_busy() {
            return;
        }
        let counted: Vec<(String, Money)> =
            self.shift.borrow().counts.iter().filter_map(|(code, _, amount)| amount.map(|a| (code.clone(), Money::from_sum(a)))).collect();
        if !counted.iter().any(|c| c.0 == CASH) {
            return;
        }
        let note = v.get_close_note().trim().to_string();
        self.shift.borrow_mut().note = note.clone();
        v.set_busy(true);
        v.set_confirm_error("".into());
        v.set_close_error("".into());
        v.set_close_blocked(false);
        let till = self.till();
        let weak = Rc::downgrade(self);
        let cash = counted.iter().find(|c| c.0 == CASH).map(|c| c.1);
        spawn(
            Lane::Order,
            move || match till.end_shift(&counted, &note) {
                Ok(closed) => Ok(Some(closed)),
                // The answer was lost on the way back, or the till server is
                // still totting up a long shift: once it has no open shift for
                // this cashier, this close went through.
                Err(e) if e.is_network() => {
                    for _ in 0..20 {
                        if let Ok(None) = till.current_shift() {
                            return Ok(None);
                        }
                        std::thread::sleep(std::time::Duration::from_secs(3));
                    }
                    Err(e)
                }
                Err(e) => Err(e),
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let v = ui.global::<ShiftView>();
                v.set_busy(false);
                v.set_confirm_open(false);
                match res {
                    Ok(Some(closed)) => app.shift_closed(closed, cash),
                    Ok(None) => {
                        log::warn!("shift close: the answer was lost, but the till has no open shift any more: it closed");
                        let last = app.shift.borrow().shift.clone();
                        match last {
                            Some(shift) => app.shift_closed(shift, cash),
                            None => {
                                v.set_close_open(false);
                                app.refresh_shift();
                            }
                        }
                    }
                    // Closed meanwhile: by an earlier try whose answer never came
                    // (a slow till PC), on another till, or by a manager. The
                    // cashier still gets the result and the Z report.
                    Err(ApiError::Refused { status: 404, .. }) => {
                        app.ui().global::<crate::Session>().set_shift_open(false);
                        app.toast(&tr("Bu smena allaqachon yopilgan", "Эта смена уже закрыта", "This shift is already closed"), "good");
                        let last = app.shift.borrow().shift.clone();
                        match last {
                            Some(shift) => app.shift_closed(shift, cash),
                            None => {
                                v.set_close_open(false);
                                app.refresh_shift();
                            }
                        }
                    }
                    Err(ApiError::Refused { status: 400, message, .. }) if message.to_lowercase().contains("unpaid") => {
                        app.shift.borrow_mut().step = 0;
                        app.render_close();
                        v.set_close_blocked(true);
                        v.set_close_error(tr(
                            "Toʻlanmagan buyurtmalar bor — avval ularni toʻlang yoki bekor qiling",
                            "Есть неоплаченные заказы — сначала оплатите или отмените их",
                            "There are unpaid orders: pay or cancel them first",
                        ));
                        app.check_before_close();
                    }
                    Err(e) => v.set_close_error(e.say().into()),
                }
            },
        );
    }

    fn shift_closed(self: &Rc<Self>, closed: Shift, cash: Option<Money>) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        let icons = ui.global::<Icons>();
        let money = |m: Option<Money>| m.map_or_else(|| "—".to_string(), |m| m.display());
        let accent = ui.global::<crate::Theme>().get_accent();
        // What the till expected: its answer, else the figure read at the count.
        let expected = closed.expected_cash.or(self.shift.borrow().expected);
        let difference = cash.zip(expected).map(|(c, e)| c - e);
        let mut tiles = vec![
            StatTile {
                label: tr("Tushum", "Выручка", "Revenue"),
                value: money(closed.total_revenue).into(),
                note: format!("{} {}", closed.total_orders.unwrap_or(0), tr("ta buyurtma", "заказов", "orders")).into(),
                icon: icons.get_trending_up(),
                tone: accent,
            },
            StatTile {
                label: tr("Sanalgan naqd", "Пересчитано наличных", "Cash counted"),
                value: money(cash).into(),
                note: SharedString::new(),
                icon: icons.get_banknote(),
                tone: method_tone(CASH),
            },
            StatTile {
                label: tr("Kutilgan naqd", "Ожидалось наличных", "Cash expected"),
                value: money(expected).into(),
                note: SharedString::new(),
                icon: icons.get_wallet(),
                tone: crate::theme::hex(0x2F6BDB),
            },
        ];
        if let Some(d) = difference {
            let (tone, note) = if d.is_zero() {
                (crate::theme::hex(0x1F9D57), tr("toʻgʻri", "сходится", "exact"))
            } else if d > Money::ZERO {
                (crate::theme::hex(0xC77700), tr("ortiqcha", "излишек", "over"))
            } else {
                (crate::theme::hex(0xD23B3B), tr("kam", "недостача", "short"))
            };
            let value = if d > Money::ZERO { format!("+{}", d.display()) } else { d.display() };
            tiles.push(StatTile { label: tr("Farq", "Разница", "Difference"), value: value.into(), note, icon: icons.get_calculator(), tone });
        }
        log::info!(
            "shift #{} closed: counted cash {}, expected {}, difference {}{}",
            closed.id,
            money(cash),
            money(expected),
            money(difference),
            if self.shift.borrow().recounts > 0 { " (counted again)" } else { "" }
        );
        v.set_result_title(format!("{} #{} {}", tr("Smena", "Смена", "Shift"), closed.id, tr("yopildi", "закрыта", "closed")).into());
        v.set_result(ModelRc::new(VecModel::from(tiles)));
        {
            let mut st = self.shift.borrow_mut();
            st.expected = expected;
            st.step = 3;
            st.shift = Some(closed.clone());
        }
        self.render_close();
        self.ui().global::<crate::Session>().set_shift_open(false);
        // The Z report, with the breakdown of the shift's orders.
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Slow,
            move || shift_breakdown(&till, &closed),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                match res {
                    Ok(b) => app.shift.borrow_mut().breakdown = Some(b),
                    Err(e) => log::warn!("the shift's orders could not be read for the report: {e}"),
                }
                if app.settings.borrow().print_rules.shift_report_on_close && !app.printers_for(|p| p.receipts).is_empty() {
                    app.print_shift_report();
                }
            },
        );
    }

    fn close_cancel(self: &Rc<Self>) {
        let ui = self.ui();
        let v = ui.global::<ShiftView>();
        if v.get_busy() {
            return;
        }
        if v.get_confirm_open() {
            self.confirm_cancel();
            return;
        }
        if self.shift.borrow().step == 3 {
            v.set_close_open(false);
            self.lock();
            return;
        }
        v.set_close_open(false);
    }

    /// The Z report of the shift just closed.
    pub(super) fn shift_report(&self) -> Option<Doc> {
        let st = self.shift.borrow();
        let shift = st.shift.as_ref()?;
        let counted: Vec<(String, Money)> = st.counts.iter().filter_map(|(code, _, a)| a.map(|a| (code.clone(), Money::from_sum(a)))).collect();
        let s = self.s.borrow();
        let by = s.user.as_ref().map(|u| format!("{} {}", u.first_name, u.last_name).trim().to_string()).unwrap_or_default();
        let r = ShiftReport {
            kind: ReportKind::Z,
            shift,
            expenses: &st.expenses,
            counted: &counted,
            expected_cash: st.expected,
            note: &st.note,
            recounts: st.recounts,
            breakdown: st.breakdown.as_ref(),
            printed_by: &by,
        };
        Some(crate::receipts::shift_report(&r, &self.settings.borrow().receipt, &s.methods))
    }

    /// The X report: the shift so far, without closing it. Cashiers get it
    /// without the expected cash (they count blind).
    pub(super) fn print_x_report(self: &Rc<Self>) {
        let printers = self.printers_for(|p| p.receipts);
        if printers.is_empty() {
            self.no_printer();
            return;
        }
        let ui = self.ui();
        ui.global::<ShiftView>().set_printing(true);
        let manager = self.can_manage();
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Slow,
            move || -> Result<_, ApiError> {
                let Some(shift) = till.current_shift()? else {
                    return Ok(None);
                };
                let expenses = till.expenses(shift.id)?;
                let breakdown = shift_breakdown(&till, &shift).map_err(|e| log::warn!("the shift's orders could not be read for the X report: {e}")).ok();
                Ok(Some((shift, expenses, breakdown)))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                app.ui().global::<ShiftView>().set_printing(false);
                let (shift, expenses, breakdown) = match res {
                    Ok(Some(found)) => found,
                    Ok(None) => {
                        app.toast(&tr("Ochiq smena yoʻq", "Нет открытой смены", "There is no open shift"), "bad");
                        return;
                    }
                    Err(e) => {
                        app.fail(&e);
                        return;
                    }
                };
                let doc = {
                    let s = app.s.borrow();
                    let by = s.user.as_ref().map(|u| format!("{} {}", u.first_name, u.last_name).trim().to_string()).unwrap_or_default();
                    let r = ShiftReport {
                        kind: ReportKind::X,
                        shift: &shift,
                        expenses: &expenses,
                        counted: &[],
                        expected_cash: if manager { shift.expected_cash } else { None },
                        note: "",
                        recounts: 0,
                        breakdown: breakdown.as_ref(),
                        printed_by: &by,
                    };
                    crate::receipts::shift_report(&r, &app.settings.borrow().receipt, &s.methods)
                };
                log::info!("X report of shift #{} printed", shift.id);
                for setup in app.printers_for(|p| p.receipts) {
                    app.print_on(setup, doc.clone(), Default::default(), false, |app, ok| {
                        if ok {
                            app.toast(&tr("X hisobot chop etildi", "X-отчёт напечатан", "X report printed"), "good");
                        }
                    });
                }
            },
        );
    }

    /// Opens the orders board on one of its filters.
    pub(super) fn show_board_filter(self: &Rc<Self>, filter: usize) {
        self.set_board_filter(filter);
        self.go(Screen::Orders);
    }
}

/// What a count row is counted from.
fn count_hint(code: &str) -> SharedString {
    match code {
        CASH => tr("Kassadagi naqd pul", "Наличные в кассе", "The cash in the drawer"),
        "UZCARD" | "HUMO" | "CARD" => tr("Terminalning kunlik hisobotidan", "Из дневного отчёта терминала", "From the card terminal's day report"),
        "PAYME" => tr("Payme ilovasidagi tushum", "Поступления в приложении Payme", "The takings in the Payme app"),
        _ => SharedString::new(),
    }
}

/// The breakdown of a shift's paid orders (on a worker).
fn shift_breakdown(till: &alpha_pos_api::Till, shift: &Shift) -> Result<Breakdown, ApiError> {
    let from = shift.start_time.as_deref().and_then(time::parse).unwrap_or(0);
    let to = shift.end_time.as_deref().and_then(time::parse).map_or(i64::MAX, |t| t + 1);
    let cashier = shift.user.as_ref().and_then(|u| u.id);
    let orders = till.shift_orders(cashier, from, true)?;
    let mine: Vec<_> = orders.iter().filter(|o| report::in_shift(o, cashier, from, to)).collect();
    Ok(report::breakdown(&mine, TOP))
}

/// The keypad's effect on a whole-sum amount: digits, "000" and "back".
fn keyed(sum: i64, key: &str) -> i64 {
    let next = match key {
        "back" => sum / 10,
        "000" => sum.saturating_mul(1_000),
        d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => sum.saturating_mul(10) + i64::from(d.as_bytes()[0] - b'0'),
        _ => sum,
    };
    if next > MAX_SUM { sum } else { next }
}
