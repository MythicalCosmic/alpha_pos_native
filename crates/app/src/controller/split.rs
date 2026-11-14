//! Splitting the bill on the pay sheet: evenly between guests, or by who had
//! which dish (each portion of a line can go to a different guest). Each
//! guest pays their share in their own method, with change for cash; once all
//! have paid, one payment settles the order on the till (core `split`).

use std::collections::HashMap;
use std::rc::Rc;

use alpha_pos_core::Money;
use alpha_pos_core::split::{self, Guest};
use alpha_pos_core::tender::{CASH, Checkout};
use alpha_pos_core::ticket::LineKind;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::App;
use crate::i18n::tr;
use crate::{AppWindow, GuestRow, PayLine, Payment};

/// Guests a bill can be split between.
const MAX_GUESTS: usize = 8;

#[derive(Default)]
pub(super) struct SplitState {
    /// 0 one payment, 1 evenly, 2 by dishes.
    pub(super) mode: i32,
    pub(super) guests: Vec<Guest>,
    pub(super) current: usize,
    /// By dishes: for each ticket line, the guest of each portion.
    owners: HashMap<u64, Vec<usize>>,
}

impl SplitState {
    pub(super) fn active(&self) -> bool {
        self.mode != 0 && !self.guests.is_empty()
    }
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let pay = ui.global::<Payment>();
    on!(app, pay, on_set_split_mode, |app, mode| app.set_split_mode(mode));
    on!(app, pay, on_set_guest_count, |app, n| app.set_guest_count(n.max(1) as usize));
    on!(app, pay, on_pick_guest, |app, i| app.pick_guest(i.max(0) as usize));
    on!(app, pay, on_assign_unit, |app, line, unit| app.assign_unit(line as u64, unit.max(0) as usize));
    on!(app, pay, on_guest_paid, |app| app.guest_paid());
    on!(app, pay, on_guest_undo, |app, i| app.guest_undo(i.max(0) as usize));
}

impl App {
    /// The bill to share: what the pay sheet shows as due.
    fn split_due(&self) -> Money {
        let s = self.s.borrow();
        s.ticket.total().after_discount(s.pay_pct)
    }

    /// The method a guest starts on: the one they used, else cash.
    fn default_method(&self) -> String {
        let s = self.s.borrow();
        s.methods.iter().find(|m| m.code == CASH).or(s.methods.first()).map_or(CASH.to_string(), |m| m.code.clone())
    }

    pub(super) fn reset_split(&self) {
        *self.split.borrow_mut() = SplitState::default();
    }

    fn set_split_mode(&self, mode: i32) {
        let lines: Vec<(u64, i64)> = self.s.borrow().ticket.lines.iter().filter(|l| l.kind == LineKind::Normal).map(|l| (l.key, l.qty.max(1))).collect();
        {
            let mut sp = self.split.borrow_mut();
            sp.mode = mode.clamp(0, 2);
            sp.current = 0;
            sp.owners.clear();
            if sp.mode == 0 {
                sp.guests.clear();
            } else {
                let n = sp.guests.len().clamp(2, MAX_GUESTS);
                sp.guests = vec![Guest::new(Money::ZERO); n];
                if sp.mode == 2 {
                    // Everything starts with the first guest; taps move portions.
                    for (key, qty) in lines {
                        sp.owners.insert(key, vec![0; qty.min(20) as usize]);
                    }
                }
            }
        }
        self.recompute_shares(true);
        self.focus_guest();
    }

    fn set_guest_count(&self, n: usize) {
        let n = n.clamp(2, MAX_GUESTS);
        {
            let mut sp = self.split.borrow_mut();
            if sp.mode == 0 {
                return;
            }
            sp.guests = vec![Guest::new(Money::ZERO); n];
            sp.current = 0;
            // Portions of guests who are gone go back to the first one.
            for owners in sp.owners.values_mut() {
                for g in owners.iter_mut() {
                    if *g >= n {
                        *g = 0;
                    }
                }
            }
        }
        self.recompute_shares(true);
        self.focus_guest();
    }

    /// The shares again (the bill, the guests or who had what changed). A
    /// guest whose share moved has to pay again.
    pub(super) fn recompute_shares(&self, reset_paid: bool) {
        let due = self.split_due();
        let listed: HashMap<u64, Money> = self.s.borrow().ticket.lines.iter().map(|l| (l.key, l.unit)).collect();
        let mut sp = self.split.borrow_mut();
        if sp.mode == 0 || sp.guests.is_empty() {
            return;
        }
        let n = sp.guests.len();
        let shares = if sp.mode == 1 {
            split::even(due, n)
        } else {
            let mut owned = vec![Money::ZERO; n];
            for (key, owners) in &sp.owners {
                let price = listed.get(key).copied().unwrap_or(Money::ZERO);
                for g in owners {
                    owned[(*g).min(n - 1)] += price;
                }
            }
            split::by_dishes(due, &owned)
        };
        for (g, share) in sp.guests.iter_mut().zip(shares) {
            if g.share != share || reset_paid {
                *g = Guest::new(share);
            }
        }
    }

    /// The pay pad works for the selected guest: their share is the total.
    fn focus_guest(&self) {
        let method = self.default_method();
        let (share, mode) = {
            let sp = self.split.borrow();
            (sp.guests.get(sp.current).map(|g| g.share), sp.mode)
        };
        {
            let mut s = self.s.borrow_mut();
            let due = s.ticket.total().after_discount(s.pay_pct);
            let total = if mode == 0 { due } else { share.unwrap_or(due) };
            match s.checkout.as_mut() {
                Some(c) => {
                    c.retotal(total);
                    c.pick(&method);
                }
                None => s.checkout = Some(Checkout::new(total, &method)),
            }
            s.pay_key = None;
        }
        self.render_payment();
    }

    fn pick_guest(&self, i: usize) {
        {
            let mut sp = self.split.borrow_mut();
            if i >= sp.guests.len() {
                return;
            }
            sp.current = i;
        }
        self.focus_guest();
    }

    /// By dishes: a portion goes to the selected guest; tapped again, to the
    /// next one.
    fn assign_unit(&self, line: u64, unit: usize) {
        {
            let mut sp = self.split.borrow_mut();
            let (current, n) = (sp.current, sp.guests.len().max(1));
            let Some(owners) = sp.owners.get_mut(&line) else { return };
            let Some(owner) = owners.get_mut(unit) else { return };
            *owner = if *owner == current { (current + 1) % n } else { current };
        }
        self.recompute_shares(false);
        self.focus_guest();
    }

    /// The selected guest paid what the pad shows, in its method.
    fn guest_paid(&self) {
        let (method, received) = {
            let s = self.s.borrow();
            let Some(c) = s.checkout.as_ref() else { return };
            (c.method.clone(), c.current())
        };
        let problem = {
            let sp = self.split.borrow();
            let Some(g) = sp.guests.get(sp.current) else { return };
            if method != CASH && received != g.share {
                Some(tr("Karta bilan aynan ulush summasi olinadi", "Картой — ровно сумма доли", "A card pays exactly the share"))
            } else if method == CASH && received < g.share {
                Some(tr("Ulushdan kam", "Меньше доли", "Less than the share"))
            } else {
                None
            }
        };
        if let Some(p) = problem {
            self.ui().global::<Payment>().set_error(p);
            return;
        }
        {
            let mut sp = self.split.borrow_mut();
            let i = sp.current;
            if let Some(g) = sp.guests.get_mut(i) {
                g.method = method;
                g.received = received;
                g.paid = true;
            }
            // On to the next guest who has not paid.
            let n = sp.guests.len();
            if let Some(next) = (1..=n).map(|k| (i + k) % n).find(|j| !sp.guests[*j].paid && !sp.guests[*j].share.is_zero()) {
                sp.current = next;
            }
        }
        self.ui().global::<Payment>().set_error(SharedString::new());
        self.focus_guest();
    }

    fn guest_undo(&self, i: usize) {
        {
            let mut sp = self.split.borrow_mut();
            let Some(g) = sp.guests.get_mut(i) else { return };
            let share = g.share;
            *g = Guest::new(share);
            sp.current = i;
        }
        self.focus_guest();
    }

    /// The split part of the pay sheet.
    pub(super) fn render_split(&self) {
        let ui = self.ui();
        let pay = ui.global::<Payment>();
        let tones = pay.get_guest_tones();
        let tone = |i: usize| tones.row_data(i % tones.row_count().max(1)).unwrap_or_default();
        let s = self.s.borrow();
        let sp = self.split.borrow();
        let label_of = |code: &str| s.methods.iter().find(|m| m.code == code).map_or(code.to_string(), |m| m.label.clone());
        let lines: Vec<PayLine> = s
            .ticket
            .lines
            .iter()
            .map(|l| PayLine {
                key: l.key as i32,
                name: l.name.clone().into(),
                qty: l.qty as i32,
                total: l.total().display().into(),
                units: ModelRc::new(VecModel::from(sp.owners.get(&l.key).map(|o| o.iter().map(|g| *g as i32).collect::<Vec<_>>()).unwrap_or_default())),
            })
            .collect();
        pay.set_lines(ModelRc::new(VecModel::from(lines)));
        pay.set_split_mode(sp.mode);
        let guests: Vec<GuestRow> = sp
            .guests
            .iter()
            .enumerate()
            .map(|(i, g)| GuestRow {
                label: format!("{}-{}", i + 1, tr("mehmon", "гость", "guest")).into(),
                share: g.share.display().into(),
                method: if g.paid { label_of(&g.method).into() } else { SharedString::new() },
                paid: g.paid,
                empty: g.share.is_zero() && !g.paid,
                change: if g.change() > Money::ZERO { g.change().display().into() } else { SharedString::new() },
                tone: tone(i),
            })
            .collect();
        pay.set_guests(ModelRc::new(VecModel::from(guests)));
        pay.set_guest(sp.current as i32);
        pay.set_all_paid(sp.active() && split::settled(&sp.guests));
        let change = split::change(&sp.guests);
        pay.set_split_change(if change > Money::ZERO { change.display().into() } else { SharedString::new() });
    }
}

use slint::Model;
