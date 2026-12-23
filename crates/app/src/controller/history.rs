//! A customer's history, shown with the caller and the member card: how
//! often they come, what they usually order (one tap adds it), and their
//! last order again in one tap. From the till's `/clients/lookup`.

use std::rc::Rc;

use alpha_pos_core::model::ClientHistory;
use alpha_pos_core::time;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::App;
use super::orders::age;
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Calls, History, UsualDish};

#[derive(Default)]
pub(super) struct HistoryState {
    /// Whose history is shown (canonical phone).
    phone: String,
    /// The last order's dishes: product and quantity.
    last: Vec<(i64, i64)>,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let h = ui.global::<History>();
    on!(app, h, on_add_usual, |app, id| app.add_product_by_id(id as i64));
    on!(app, h, on_repeat_last, |app| app.repeat_last());
}

impl App {
    /// Loads the history of `phone` (digits) into the History panel.
    pub(super) fn load_history(self: &Rc<Self>, phone: &str) {
        let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
        // A national number gets the cafe's country code (998, or 90 in Istanbul).
        let phone = crate::phone::full(&digits).unwrap_or(digits);
        if phone.len() < crate::phone::PLAN.national {
            return;
        }
        if self.history.borrow().phone == phone {
            return;
        }
        self.clear_history();
        self.history.borrow_mut().phone = phone.clone();
        let till = self.till();
        let weak = Rc::downgrade(self);
        let asked = phone.clone();
        spawn(
            Lane::Side,
            move || till.client_by_phone(&asked),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if app.history.borrow().phone != phone {
                    return; // someone else's history arrived late
                }
                if let Ok(Some(h)) = res {
                    app.show_history(&h);
                }
            },
        );
    }

    pub(super) fn clear_history(&self) {
        *self.history.borrow_mut() = HistoryState::default();
        let ui = self.ui();
        let h = ui.global::<History>();
        h.set_known(false);
        h.set_usual(ModelRc::default());
        h.set_can_repeat(false);
        h.set_last(SharedString::new());
    }

    fn show_history(&self, history: &ClientHistory) {
        let ui = self.ui();
        let h = ui.global::<History>();
        let s = &history.stats;
        if s.order_count > 0 {
            let mut parts = vec![format!("{} {}", s.order_count, tr("ta buyurtma", "заказов", "orders"))];
            if let Some(t) = s.last_order_at.as_deref().and_then(time::parse) {
                let days = (time::now() - t) / 86_400;
                let minutes = time::minutes_ago(t);
                parts.push(match days {
                    0 if minutes < 1 => tr("oxirgisi hozirgina", "последний только что", "last just now").to_string(),
                    0 => format!("{} {} {}", tr("oxirgisi", "последний", "last"), age(minutes), tr("oldin", "назад", "ago")),
                    d => format!("{} {d} {}", tr("oxirgisi", "последний", "last"), tr("kun oldin", "дн. назад", "days ago")),
                });
            }
            if let Some(m) = s.total_spent {
                parts.push(format!("{} {}", m.display(), crate::brand::currency()));
            }
            h.set_summary(parts.join(" · ").into());
            h.set_known(true);
        }
        // Only dishes that are on today's menu can be added.
        let menu_has = |id: i64| self.s.borrow().menu.as_ref().and_then(|m| m.product(id)).is_some_and(|p| !p.price.is_zero());
        let usual: Vec<UsualDish> = history
            .frequent_products
            .iter()
            .filter(|f| menu_has(f.product_id))
            .take(6)
            .map(|f| UsualDish { id: f.product_id as i32, name: f.name.clone().into(), times: f.total_qty.max(f.times_ordered) as i32 })
            .collect();
        h.set_usual(ModelRc::new(VecModel::from(usual)));
        let last = history.orders.iter().find(|o| o.status != alpha_pos_core::model::OrderStatus::Cancelled);
        let dishes: Vec<(i64, i64, String)> = last
            .map(|o| {
                o.items
                    .iter()
                    .filter(|i| i.smart_coin_kind().is_none())
                    .filter_map(|i| i.product().filter(|id| menu_has(*id)).map(|id| (id, i.quantity.max(1), i.name())))
                    .collect()
            })
            .unwrap_or_default();
        h.set_last(dishes.iter().map(|(_, q, n)| if *q > 1 { format!("{n} ×{q}") } else { n.clone() }).collect::<Vec<_>>().join(", ").into());
        h.set_can_repeat(!dishes.is_empty());
        self.history.borrow_mut().last = dishes.into_iter().map(|(id, q, _)| (id, q)).collect();
    }

    /// The last order's dishes onto the ticket. From the caller popup this
    /// starts the caller's new order first.
    fn repeat_last(self: &Rc<Self>) {
        let ui = self.ui();
        if ui.global::<Calls>().get_caller_open() {
            self.caller_new_order();
        }
        let last = self.history.borrow().last.clone();
        for (id, qty) in last {
            for _ in 0..qty.min(20) {
                self.add_product_by_id(id);
            }
        }
        self.toast(&tr("Oxirgi buyurtma qoʻshildi", "Прошлый заказ добавлен", "The last order is on the ticket"), "good");
    }
}
