//! The order ticket on the right of the order screen.
//!
//! A new ticket is a local draft: taps change it instantly and nothing goes
//! to the till (and so to the kitchen) until the cashier pays or sends it.
//! Smart Coin gifts and perks can only be added to an order that exists on
//! the till, so on a draft they wait as pending lines and are applied right
//! after the order is created. Once on the till, the till's totals win.

use crate::model::{Order, OrderType, Product, SmartCoinLine};
use crate::money::Money;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineKind {
    Normal,
    /// A gift or Coffee Club code (one unit, price 0).
    Gift {
        code: String,
    },
    /// A level perk: "member_price", "free_sauce" or "drink_upsize" (one unit).
    Perk {
        perk: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Stable id for the screen; never sent to the till.
    pub key: u64,
    /// The till's line id once the order exists there.
    pub item_id: Option<i64>,
    pub product_id: i64,
    pub name: String,
    pub unit: Money,
    pub qty: i64,
    pub detail: String,
    pub kind: LineKind,
}

impl Line {
    pub fn total(&self) -> Money {
        self.unit * self.qty
    }
    pub fn is_smart_coin(&self) -> bool {
        self.kind != LineKind::Normal
    }
}

/// Each new ticket gets the next serial number.
static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Debug, Clone, Default)]
pub struct Ticket {
    /// Which ticket this is. An answer from the till that arrives after the
    /// cashier moved on to another ticket carries an old serial and is
    /// dropped instead of landing on the wrong customer's order.
    pub serial: u64,
    pub order_id: Option<i64>,
    pub number: Option<String>,
    pub order_type: OrderType,
    pub lines: Vec<Line>,
    /// The member's canonical phone (998…), put on the order.
    pub phone: Option<String>,
    /// The customer's name, when the cashier typed one.
    pub customer_name: String,
    /// Where a delivery goes.
    pub address: String,
    /// The delivery point picked on the map (latitude, longitude).
    pub location: Option<(f64, f64)>,
    /// The point the till already has in the order's address.
    pub location_sent: Option<(f64, f64)>,
    pub note: String,
    /// The till's total once the order exists (discounts included).
    pub server_total: Option<Money>,
    pub paid: bool,
    next_key: u64,
}

/// What the cashier's tap on "−" did.
#[derive(Debug, PartialEq, Eq)]
pub enum Minus {
    Decreased,
    Removed(Line),
    Missing,
}

impl Ticket {
    pub fn new(order_type: OrderType) -> Ticket {
        Ticket { order_type, serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed), ..Ticket::default() }
    }

    pub fn is_draft(&self) -> bool {
        self.order_id.is_none()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    fn key(&mut self) -> u64 {
        self.next_key += 1;
        self.next_key
    }

    /// Adds one unit, merging with a plain line of the same dish, like the
    /// till does (`add-item` merges into an unready, non–Smart Coin line).
    pub fn add(&mut self, product: &Product) -> u64 {
        if let Some(line) = self.lines.iter_mut().find(|l| l.product_id == product.id && l.kind == LineKind::Normal && l.detail.is_empty()) {
            line.qty += 1;
            return line.key;
        }
        let key = self.key();
        self.lines.push(Line {
            key,
            item_id: None,
            product_id: product.id,
            name: product.name.clone(),
            unit: product.price,
            qty: 1,
            detail: String::new(),
            kind: LineKind::Normal,
        });
        key
    }

    /// A Smart Coin line waiting to be claimed on the till.
    pub fn add_smart_coin(&mut self, kind: LineKind, product_id: i64, name: &str, unit: Money) -> u64 {
        let key = self.key();
        let detail = match &kind {
            LineKind::Gift { code } => format!("Smart Coin {code}"),
            LineKind::Perk { .. } => "Smart Coin".to_string(),
            LineKind::Normal => String::new(),
        };
        self.lines.push(Line { key, item_id: None, product_id, name: name.to_string(), unit, qty: 1, detail, kind });
        key
    }

    pub fn line(&self, key: u64) -> Option<&Line> {
        self.lines.iter().find(|l| l.key == key)
    }

    pub fn line_mut(&mut self, key: u64) -> Option<&mut Line> {
        self.lines.iter_mut().find(|l| l.key == key)
    }

    /// Smart Coin lines are one unit each and cannot grow.
    pub fn plus(&mut self, key: u64) -> bool {
        match self.line_mut(key) {
            Some(l) if l.kind == LineKind::Normal => {
                l.qty += 1;
                true
            }
            _ => false,
        }
    }

    pub fn minus(&mut self, key: u64) -> Minus {
        let Some(pos) = self.lines.iter().position(|l| l.key == key) else { return Minus::Missing };
        if self.lines[pos].qty > 1 && self.lines[pos].kind == LineKind::Normal {
            self.lines[pos].qty -= 1;
            Minus::Decreased
        } else {
            Minus::Removed(self.lines.remove(pos))
        }
    }

    pub fn set_detail(&mut self, key: u64, detail: &str) {
        if let Some(l) = self.line_mut(key)
            && l.kind == LineKind::Normal
        {
            l.detail = detail.trim().to_string();
        }
    }

    /// How many of a dish the ticket holds (the badge on its menu tile).
    pub fn count(&self, product_id: i64) -> i64 {
        self.lines.iter().filter(|l| l.product_id == product_id && l.kind == LineKind::Normal).map(|l| l.qty).sum()
    }

    pub fn subtotal(&self) -> Money {
        self.lines.iter().map(Line::total).sum()
    }

    /// What the customer pays: the till's figure once the order exists.
    pub fn total(&self) -> Money {
        self.server_total.unwrap_or_else(|| self.subtotal())
    }

    pub fn units(&self) -> i64 {
        self.lines.iter().map(|l| l.qty).sum()
    }

    /// The plain lines for `POST /orders/create` (product, quantity, note).
    /// Smart Coin lines are claimed separately once the order exists.
    pub fn create_items(&self) -> Vec<(i64, i64, Option<String>)> {
        self.lines.iter().filter(|l| l.kind == LineKind::Normal).map(|l| (l.product_id, l.qty, (!l.detail.is_empty()).then(|| l.detail.clone()))).collect()
    }

    /// Smart Coin lines still to claim on the till.
    pub fn pending_smart_coin(&self) -> Vec<&Line> {
        self.lines.iter().filter(|l| l.is_smart_coin() && l.item_id.is_none()).collect()
    }

    /// Rebuilds the ticket from the till's order (after create, edits or a
    /// re-read): the till's lines, ids and total win; screen keys are kept
    /// for lines that are still there so nothing jumps.
    pub fn sync_from(&mut self, order: &Order) {
        self.order_id = Some(order.id);
        self.number = Some(order.number());
        self.order_type = order.order_type;
        self.paid = order.is_paid;
        self.server_total = Some(order.total_amount);
        if let Some(p) = order.phone_number.as_deref().filter(|p| !p.is_empty()) {
            self.phone = Some(p.to_string());
        }
        if let Some(name) = order.customer.as_ref().and_then(|c| c.name.as_deref()).filter(|n| !n.trim().is_empty()) {
            self.customer_name = name.trim().to_string();
        }
        if let Some(a) = order.delivery_address.as_deref().filter(|a| !a.trim().is_empty()) {
            self.address = a.trim().to_string();
        }
        if let Some(d) = order.description.as_deref().filter(|d| !d.trim().is_empty()) {
            self.note = d.trim().to_string();
        }
        let old = std::mem::take(&mut self.lines);
        let mut lines = Vec::with_capacity(order.items.len());
        for item in &order.items {
            let kind = match item.smart_coin_kind() {
                Some(SmartCoinLine::Gift(code)) => LineKind::Gift { code },
                Some(SmartCoinLine::Perk(name)) => LineKind::Perk { perk: name },
                None => LineKind::Normal,
            };
            let product_id = item.product().unwrap_or_default();
            let reused = old
                .iter()
                .find(|l| l.item_id == Some(item.id))
                .or_else(|| old.iter().find(|l| l.item_id.is_none() && l.product_id == product_id && l.kind == kind))
                .map(|l| l.key)
                .filter(|k| !lines.iter().any(|l: &Line| l.key == *k));
            let key = match reused {
                Some(k) => k,
                None => self.key(),
            };
            lines.push(Line {
                key,
                item_id: Some(item.id),
                product_id,
                name: item.name(),
                unit: item.price,
                qty: item.quantity,
                detail: item.detail.clone().unwrap_or_default(),
                kind,
            });
        }
        self.lines = lines;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OrderItem;

    fn product(id: i64, name: &str, sum: i64) -> Product {
        Product { id, name: name.into(), price: Money::from_sum(sum), ..Product::default() }
    }

    #[test]
    fn taps_merge_and_count() {
        let mut t = Ticket::new(OrderType::Hall);
        let burger = product(29, "Burger", 30_000);
        let cola = product(249, "Cola", 7_000);
        let a = t.add(&burger);
        assert_eq!(t.add(&burger), a);
        t.add(&cola);
        assert_eq!(t.count(29), 2);
        assert_eq!(t.subtotal(), Money::from_sum(67_000));
        assert_eq!(t.units(), 3);
        assert_eq!(t.minus(a), Minus::Decreased);
        assert!(matches!(t.minus(a), Minus::Removed(_)));
        assert_eq!(t.count(29), 0);
        assert_eq!(t.create_items(), vec![(249, 1, None)]);
    }

    #[test]
    fn a_line_with_a_note_is_its_own_line() {
        let mut t = Ticket::new(OrderType::Hall);
        let burger = product(29, "Burger", 30_000);
        let a = t.add(&burger);
        t.set_detail(a, "Piyozsiz");
        let b = t.add(&burger);
        assert_ne!(a, b);
        assert_eq!(t.create_items(), vec![(29, 1, Some("Piyozsiz".into())), (29, 1, None)]);
    }

    #[test]
    fn smart_coin_lines_stay_one_unit_and_wait_for_the_till() {
        let mut t = Ticket::new(OrderType::Pickup);
        t.add(&product(29, "Burger", 30_000));
        let g = t.add_smart_coin(LineKind::Gift { code: "GIFT-7KQ2PZ".into() }, 252, "Sous", Money::ZERO);
        assert!(!t.plus(g));
        assert_eq!(t.pending_smart_coin().len(), 1);
        assert_eq!(t.create_items().len(), 1, "gifts are not sent with the order");
        assert!(matches!(t.minus(g), Minus::Removed(l) if l.kind == LineKind::Gift { code: "GIFT-7KQ2PZ".into() }));
    }

    #[test]
    fn the_tills_order_wins_after_create() {
        let mut t = Ticket::new(OrderType::Hall);
        let k = t.add(&product(29, "Burger", 30_000));
        t.add(&product(29, "Burger", 30_000));
        let order = Order {
            id: 55,
            display_id: Some(serde_json::json!(128)),
            total_amount: Money::from_sum(54_000),
            items: vec![
                OrderItem {
                    id: 900,
                    product_id: Some(29),
                    product_name: Some("Burger".into()),
                    quantity: 2,
                    price: Money::from_sum(30_000),
                    ..OrderItem::default()
                },
                OrderItem {
                    id: 901,
                    product_id: Some(252),
                    product_name: Some("Sous".into()),
                    quantity: 1,
                    detail: Some("Smart Coin GIFT-7KQ2PZ".into()),
                    ..OrderItem::default()
                },
            ],
            ..Order::default()
        };
        t.sync_from(&order);
        assert!(!t.is_draft());
        assert_eq!(t.number.as_deref(), Some("128"));
        assert_eq!(t.lines[0].key, k, "the screen key survives");
        assert_eq!(t.lines[0].item_id, Some(900));
        assert_eq!(t.lines[1].kind, LineKind::Gift { code: "GIFT-7KQ2PZ".into() });
        assert_eq!(t.total(), Money::from_sum(54_000), "a discount on the till is respected");
        assert_ne!(t.lines[0].key, t.lines[1].key);
    }
}

/// The mark of a dish note kept in the order note: a sent order's lines take
/// no new notes on the till, so "✎ Lavash: piyozsiz" goes into the order
/// note, which the kitchen ticket shows in its note box.
const DISH_MARK: &str = "✎ ";

/// The dish's note inside an order note ("" when it has none).
pub fn dish_note_in(order_note: &str, dish: &str) -> String {
    let head = format!("{DISH_MARK}{dish}: ");
    order_note.lines().find_map(|l| l.trim().strip_prefix(head.as_str())).map(|n| n.trim().to_string()).unwrap_or_default()
}

/// The order note with the dish's note set (or taken out when `note` is empty);
/// the order's own lines and other dishes' notes stay as they are.
pub fn with_dish_note(order_note: &str, dish: &str, note: &str) -> String {
    let head = format!("{DISH_MARK}{dish}: ");
    let note = note.trim();
    let mut lines: Vec<String> = Vec::new();
    let mut placed = false;
    for l in order_note.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if l.starts_with(head.as_str()) {
            if !note.is_empty() && !placed {
                lines.push(format!("{head}{note}"));
                placed = true;
            }
        } else {
            lines.push(l.to_string());
        }
    }
    if !note.is_empty() && !placed {
        lines.push(format!("{head}{note}"));
    }
    lines.join("\n")
}

/// The dish notes kept in an order note ("✎ Lavash: piyozsiz") and the
/// note's other lines, for the kitchen to put each note under its dish.
pub fn split_dish_notes(order_note: &str) -> (Vec<String>, Vec<(String, String)>) {
    let (mut rest, mut notes) = (Vec::new(), Vec::new());
    for line in order_note.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match line.strip_prefix(DISH_MARK).and_then(|body| body.split_once(": ")) {
            Some((dish, note)) if !dish.trim().is_empty() && !note.trim().is_empty() => {
                notes.push((dish.trim().to_string(), note.trim().to_string()))
            }
            _ => rest.push(line.to_string()),
        }
    }
    (rest, notes)
}

#[cfg(test)]
mod dish_note_tests {
    use super::{dish_note_in, split_dish_notes, with_dish_note};

    #[test]
    fn the_kitchen_takes_dish_notes_out_of_the_order_note() {
        let (rest, notes) = split_dish_notes("Tez boʻlsin\n✎ Lavash: piyozsiz\n✎ Burger: achchiq, sousiz");
        assert_eq!(rest, vec!["Tez boʻlsin".to_string()]);
        assert_eq!(notes, vec![("Lavash".into(), "piyozsiz".into()), ("Burger".into(), "achchiq, sousiz".into())]);
        assert_eq!(split_dish_notes("✎ broken"), (vec!["✎ broken".to_string()], vec![]));
    }

    #[test]
    fn a_dish_note_lives_in_its_own_line_of_the_order_note() {
        let n = with_dish_note("Tez boʻlsin", "Lavash", "piyozsiz");
        assert_eq!(n, "Tez boʻlsin\n✎ Lavash: piyozsiz");
        assert_eq!(dish_note_in(&n, "Lavash"), "piyozsiz");
        assert_eq!(dish_note_in(&n, "Burger"), "");
        let n = with_dish_note(&n, "Burger", "achchiq");
        let n = with_dish_note(&n, "Lavash", "piyozsiz, achchiq");
        assert_eq!(n, "Tez boʻlsin\n✎ Lavash: piyozsiz, achchiq\n✎ Burger: achchiq");
        assert_eq!(with_dish_note(&n, "Lavash", " "), "Tez boʻlsin\n✎ Burger: achchiq");
        assert_eq!(with_dish_note("", "Lavash", ""), "");
    }
}
