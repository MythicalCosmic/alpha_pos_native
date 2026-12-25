//! Order details: a note per dish (before the order is sent), the
//! customer's phone and name, the delivery address and a comment for the
//! kitchen. A phone typed here shows a returning customer (name, orders,
//! earlier delivery addresses to tap) and is also looked up in Smart Coin.

use std::rc::Rc;

use alpha_pos_core::model::{ClientHistory, OrderType};
use alpha_pos_core::ticket::LineKind;
use alpha_pos_core::time;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::App;
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Details, NoteLine, OrderState};

/// One-tap notes the kitchen understands at a glance.
const QUICK: [(&str, &str, &str); 9] = [
    ("Piyozsiz", "Без лука", "No onion"),
    ("Achchiq", "Острое", "Spicy"),
    ("Achchiq emas", "Не острое", "Not spicy"),
    ("Sousiz", "Без соуса", "No sauce"),
    ("Mayonezsiz", "Без майонеза", "No mayo"),
    ("Pomidorsiz", "Без помидора", "No tomato"),
    ("Ketchup bilan", "С кетчупом", "With ketchup"),
    ("Muzsiz", "Без льда", "No ice"),
    ("Alohida qadoqlang", "Упаковать отдельно", "Pack separately"),
];

/// The one-tap notes in the cashier's language.
pub(super) fn quick_notes() -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(QUICK.iter().map(|(uz, ru, en)| tr(uz, ru, en)).collect::<Vec<_>>()))
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let order = ui.global::<OrderState>();
    on!(app, order, on_open_details, |app| app.open_details());
    let d = ui.global::<Details>();
    on!(app, d, on_pick_line, |app, key| app.details_pick(key as u64));
    on!(app, d, on_quick_note, |app, i| app.details_quick(i as usize));
    on!(app, d, on_line_note_edited, |app, text| app.details_note(&text));
    on!(app, d, on_save, |app| app.details_save());
    on!(app, d, on_phone_edited, |app, text| app.details_phone(&text));
    on!(app, d, on_use_address, |app, i| {
        let ui = app.ui();
        let d = ui.global::<Details>();
        if let Some(a) = d.get_past_addresses().row_data(i.max(0) as usize) {
            d.set_address(a);
        }
    });
    on!(app, d, on_close, |app| app.ui().global::<Details>().set_open(false));
}

impl App {
    pub(super) fn open_details(&self) {
        let ui = self.ui();
        let d = ui.global::<Details>();
        {
            let s = self.s.borrow();
            let t = &s.ticket;
            d.set_draft(t.is_draft());
            d.set_single(false);
            d.set_phone(t.phone.as_deref().map(crate::phone::national).unwrap_or_default().into());
            d.set_name(t.customer_name.clone().into());
            d.set_address(t.address.clone().into());
            d.set_comment(t.note.clone().into());
            d.set_delivery(t.order_type == OrderType::Delivery);
            d.set_location(t.location.map(super::map::coords_text).unwrap_or_default().into());
        }
        // The map helps the courier; a typed address is enough.
        d.set_location_required(false);
        d.set_quick_notes(quick_notes());
        d.set_pick(-1);
        d.set_line_note("".into());
        d.set_error("".into());
        d.set_found_name("".into());
        d.set_found_note("".into());
        d.set_past_addresses(ModelRc::default());
        self.render_note_lines();
        d.set_open(true);
        let phone = d.get_phone();
        if let Some(app) = super::with_self(self) {
            app.details_phone(&phone);
        }
    }

    /// A whole phone typed: who it is, if they ordered before.
    fn details_phone(self: &Rc<Self>, text: &str) {
        let ui = self.ui();
        let d = ui.global::<Details>();
        // A complaint about the phone (or the missing point) goes once it is
        // being fixed; Save checks everything again.
        d.set_error("".into());
        let Some(phone) = crate::phone::full(text) else {
            d.set_found_name("".into());
            d.set_found_note("".into());
            d.set_past_addresses(ModelRc::default());
            return;
        };
        let till = self.till();
        let weak = Rc::downgrade(self);
        let asked = phone.clone();
        spawn(
            Lane::Side,
            move || till.client_by_phone(&asked),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let d = ui.global::<Details>();
                // The number was changed while the till looked: too late.
                if crate::phone::full(&d.get_phone()).as_deref() != Some(phone.as_str()) {
                    return;
                }
                match res {
                    Ok(Some(h)) => {
                        let (name, note, addresses) = describe(&h);
                        if d.get_name().trim().is_empty() && !name.is_empty() {
                            d.set_name(name.clone().into());
                        }
                        d.set_found_name(name.into());
                        d.set_found_note(note.into());
                        d.set_past_addresses(ModelRc::new(VecModel::from(addresses.into_iter().map(SharedString::from).collect::<Vec<_>>())));
                    }
                    Ok(None) => {
                        d.set_found_name("".into());
                        d.set_found_note(tr("Yangi mijoz", "Новый клиент", "A new customer"));
                        d.set_past_addresses(ModelRc::default());
                    }
                    Err(e) => log::warn!("customer lookup failed: {e}"),
                }
            },
        );
    }

    fn render_note_lines(&self) {
        let s = self.s.borrow();
        let comment = self.ui().global::<Details>().get_comment().to_string();
        let rows: Vec<NoteLine> = s
            .ticket
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Normal)
            .map(|l| NoteLine { key: l.key as i32, name: l.name.clone().into(), qty: l.qty as i32, note: shown_note(&l.detail, &comment, &l.name).into() })
            .collect();
        self.ui().global::<Details>().set_lines(ModelRc::new(VecModel::from(rows)));
    }

    /// One row's note changed: that row only, so the list does not jump while typing.
    fn render_note_row(&self, key: u64, note: &str) {
        let lines = self.ui().global::<Details>().get_lines();
        for i in 0..lines.row_count() {
            if let Some(mut row) = lines.row_data(i)
                && row.key as u64 == key
            {
                row.note = note.into();
                lines.set_row_data(i, row);
                return;
            }
        }
    }

    /// A dish's ✎: a small editor for that one dish's note.
    pub(super) fn open_line_note(&self, key: u64) {
        self.open_details();
        self.ui().global::<Details>().set_single(true);
        self.details_pick(key);
    }

    fn details_pick(&self, key: u64) {
        let ui = self.ui();
        let d = ui.global::<Details>();
        let (name, note) = {
            let s = self.s.borrow();
            let Some(line) = s.ticket.line(key) else { return };
            let note = if s.ticket.is_draft() { line.detail.clone() } else { shown_note(&line.detail, &d.get_comment(), &line.name) };
            (line.name.clone(), note)
        };
        d.set_pick(key as i32);
        d.set_pick_name(name.into());
        d.set_line_note(note.into());
    }

    /// The picked dish's note is now `note`: on the dish line while the order
    /// is a draft; after it was sent, as a "✎ dish: note" line of the order
    /// note (the till takes no new notes on sent lines), saved with Done.
    fn set_dish_note(&self, key: u64, note: &str) {
        let draft = self.s.borrow().ticket.is_draft();
        if draft {
            self.s.borrow_mut().ticket.set_detail(key, note);
        } else {
            let Some(name) = self.s.borrow().ticket.line(key).map(|l| l.name.clone()) else { return };
            let ui = self.ui();
            let d = ui.global::<Details>();
            d.set_comment(alpha_pos_core::ticket::with_dish_note(&d.get_comment(), &name, note).into());
        }
        self.render_note_row(key, note.trim());
    }

    /// A chip adds its note to the picked dish, or takes it off again.
    fn details_quick(&self, i: usize) {
        let ui = self.ui();
        let d = ui.global::<Details>();
        let Ok(key) = u64::try_from(d.get_pick()) else {
            return;
        };
        let Some((uz, ru, en)) = QUICK.get(i) else {
            return;
        };
        let chip = tr(uz, ru, en).to_string();
        let mut parts: Vec<String> = d.get_line_note().split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        if let Some(pos) = parts.iter().position(|p| p.eq_ignore_ascii_case(&chip)) {
            parts.remove(pos);
        } else {
            parts.push(chip);
        }
        let note = parts.join(", ");
        d.set_line_note(note.clone().into());
        self.set_dish_note(key, &note);
    }

    fn details_note(&self, text: &str) {
        let Ok(key) = u64::try_from(self.ui().global::<Details>().get_pick()) else {
            return;
        };
        self.set_dish_note(key, text);
    }

    fn details_save(self: &Rc<Self>) {
        let ui = self.ui();
        let d = ui.global::<Details>();
        let typed = d.get_phone();
        let phone = match crate::phone::full(&typed) {
            _ if !typed.chars().any(|c| c.is_ascii_digit()) => None,
            Some(phone) => Some(phone),
            None => {
                d.set_error(match crate::phone::plan() {
                    crate::phone::TURKEY => {
                        tr("Telefon raqami notoʻgʻri: 10 ta raqam kiriting", "Неверный телефон: введите 10 цифр", "That phone is not valid: type 10 digits")
                    }
                    crate::phone::UZBEKISTAN => {
                        tr("Telefon raqami notoʻgʻri: 9 ta raqam kiriting", "Неверный телефон: введите 9 цифр", "That phone is not valid: type 9 digits")
                    }
                    _ => tr(
                        "Telefon raqami notoʻgʻri: davlat kodi bilan 7–15 ta raqam kiriting",
                        "Неверный телефон: введите 7–15 цифр с кодом страны",
                        "That phone is not valid: type 7 to 15 digits with the country code",
                    ),
                });
                return;
            }
        };
        let name = d.get_name().trim().to_string();
        let address = d.get_address().trim().to_string();
        let comment = d.get_comment().trim().to_string();
        let (order, old_phone, old_note, old_address, location) = {
            let s = self.s.borrow();
            let t = &s.ticket;
            (t.order_id, t.phone.clone(), t.note.clone(), super::ticket::delivery_address(&t.address, t.location_sent), t.location)
        };
        let phone_changed = phone != old_phone;
        {
            let mut s = self.s.borrow_mut();
            if phone_changed {
                // Another number: the attached member was someone else.
                s.member = None;
            }
            s.ticket.phone = phone.clone();
            s.ticket.customer_name = name;
            s.ticket.address = address.clone();
            s.ticket.note = comment.clone();
        }
        if let Some(order_id) = order {
            // The till keeps the typed address with the map point in it.
            let full = super::ticket::delivery_address(&address, location);
            self.s.borrow_mut().ticket.location_sent = location;
            let (p, c, a) = (
                phone.clone().filter(|_| phone_changed),
                (comment != old_note).then(|| comment.clone()),
                (full != old_address).then(|| full.clone().unwrap_or_default()),
            );
            if p.is_some() || c.is_some() || a.is_some() {
                self.edit_on_till(
                    move |till| {
                        if let Some(p) = &p {
                            till.set_phone(order_id, p)?;
                        }
                        if let Some(c) = &c {
                            till.set_note(order_id, c)?;
                        }
                        if let Some(a) = &a {
                            till.set_address(order_id, a)?;
                        }
                        Ok(())
                    },
                    order_id,
                );
            }
        }
        d.set_open(false);
        self.render_ticket();
        // A new phone may belong to a Smart Coin member.
        if let Some(p) = phone.filter(|_| phone_changed) {
            self.find_member(p, false);
        }
    }
}

/// What a dish row shows: its own note, or the one kept for it in the order note.
fn shown_note(detail: &str, order_note: &str, dish: &str) -> String {
    if detail.is_empty() { alpha_pos_core::ticket::dish_note_in(order_note, dish) } else { detail.to_string() }
}

/// A returning customer in a line: their name, "12 orders · last 10.11",
/// and the addresses of their deliveries, newest first, each once.
fn describe(h: &ClientHistory) -> (String, String, Vec<String>) {
    let name = h.client.as_ref().and_then(|c| c.name.clone()).map(|n| n.trim().to_string()).unwrap_or_default();
    let mut note = format!("{} {}", h.stats.order_count, tr("ta buyurtma", "заказов", "orders"));
    if let Some(last) = h.stats.last_order_at.as_deref().and_then(time::parse) {
        note.push_str(&format!(" · {} {}", tr("oxirgisi", "последний", "last"), time::dmy(last)));
    }
    let mut addresses: Vec<String> = Vec::new();
    for o in &h.orders {
        if let Some(a) = o.delivery_address.as_deref().map(str::trim).filter(|a| !a.is_empty())
            && !addresses.iter().any(|x| x.eq_ignore_ascii_case(a))
        {
            addresses.push(a.to_string());
        }
        if addresses.len() == 4 {
            break;
        }
    }
    (name, note, addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alpha_pos_core::model::{ClientStats, Order, Ref};

    #[test]
    fn every_quick_note_has_turkish() {
        for (_, _, en) in QUICK {
            assert!(crate::i18n::turkish("", en).is_some(), "add {en:?} to crates/app/src/i18n_tr.rs");
        }
    }

    #[test]
    fn phones_are_whole_or_nothing() {
        use crate::phone::{TURKEY, UZBEKISTAN, full_in};
        assert_eq!(full_in(UZBEKISTAN, "90 123 45 67").as_deref(), Some("998901234567"));
        assert_eq!(full_in(UZBEKISTAN, "+998 (90) 123-45-67").as_deref(), Some("998901234567"));
        assert_eq!(full_in(UZBEKISTAN, "90 123"), None);
        assert_eq!(full_in(TURKEY, "0532 123 45 67").as_deref(), Some("905321234567"));
        assert_eq!(full_in(TURKEY, "532 123"), None);
    }

    #[test]
    fn earlier_addresses_are_newest_first_and_once() {
        let order = |a: Option<&str>| Order { delivery_address: a.map(str::to_string), ..Default::default() };
        let h = ClientHistory {
            client: Some(Ref { id: Some(1), name: Some(" Aziz ".into()), phone: None }),
            stats: ClientStats { order_count: 12, last_order_at: Some("2026-11-10T12:00:00+05:00".into()), ..Default::default() },
            orders: vec![order(Some("Chilonzor 5, 12")), order(None), order(Some("chilonzor 5, 12")), order(Some("Yunusobod 7")), order(Some(" "))],
            frequent_products: Vec::new(),
        };
        let (name, note, addresses) = describe(&h);
        assert_eq!(name, "Aziz");
        assert!(note.starts_with("12 ") && note.contains("10.11.2026"), "{note}");
        assert_eq!(addresses, vec!["Chilonzor 5, 12".to_string(), "Yunusobod 7".to_string()]);
    }
}
