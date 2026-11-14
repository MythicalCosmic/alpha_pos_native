//! What a shift sold, worked out from its paid orders: the breakdown the X and
//! Z reports print under the till's own totals (the till's shift figures stay
//! the authority for money; this adds the detail it does not give: card
//! types, order types, where orders came from, discounts and the best
//! sellers).
//!
//! The orders are the ones the till counts as taken in the shift: by the
//! shift's cashier, created while it was open, paid and not cancelled.

use std::collections::HashMap;

use crate::model::{Order, OrderStatus, OrderType, Origin};
use crate::money::Money;
use crate::tender::CASH;
use crate::time;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Breakdown {
    pub orders: usize,
    /// At menu prices.
    pub listed: Money,
    /// What was charged (after discounts).
    pub charged: Money,
    /// Orders that had a discount.
    pub discounted: usize,
    /// Charged per method, biggest first. Cash is what the order left after
    /// the other methods (cash lines can carry the change handed back).
    pub by_method: Vec<(String, Money)>,
    pub by_type: Vec<(OrderType, usize, Money)>,
    pub by_origin: Vec<(Origin, usize, Money)>,
    /// The best sellers: dish, portions, at menu prices.
    pub top: Vec<(String, i64, Money)>,
}

impl Breakdown {
    /// Taken off menu prices by discounts.
    pub fn discounts(&self) -> Money {
        (self.listed - self.charged).max(Money::ZERO)
    }
}

/// Whether an order counts for a shift of `user` open in `[from, to)`.
pub fn in_shift(order: &Order, user: Option<i64>, from: i64, to: i64) -> bool {
    let created = order.created_at.as_deref().and_then(time::parse);
    order.is_paid
        && order.status != OrderStatus::Cancelled
        && created.is_some_and(|t| t >= from && t < to)
        && (user.is_none() || order.cashier.as_ref().and_then(|c| c.id) == user)
}

/// The breakdown of `orders` (already the shift's), with the `top` best sellers.
pub fn breakdown(orders: &[&Order], top: usize) -> Breakdown {
    let mut b = Breakdown::default();
    let mut methods: HashMap<String, Money> = HashMap::new();
    let mut types: HashMap<OrderType, (usize, Money)> = HashMap::new();
    let mut origins: HashMap<Origin, (usize, Money)> = HashMap::new();
    let mut dishes: HashMap<String, (i64, Money)> = HashMap::new();
    for o in orders {
        let charged = o.total_amount.max(Money::ZERO);
        let listed: Money = o.items.iter().map(|i| i.price * i.quantity.max(0)).sum();
        b.orders += 1;
        b.charged += charged;
        b.listed += listed.max(charged);
        if listed > charged {
            b.discounted += 1;
        }
        // Other methods as paid; cash is the rest of the bill.
        let mut other = Money::ZERO;
        for p in o.payments.iter().filter(|p| p.method != CASH && p.amount > Money::ZERO) {
            *methods.entry(p.method.clone()).or_default() += p.amount;
            other += p.amount;
        }
        let cash = (charged - other).max(Money::ZERO);
        if cash > Money::ZERO {
            *methods.entry(CASH.to_string()).or_default() += cash;
        }
        let t = types.entry(o.order_type).or_default();
        t.0 += 1;
        t.1 += charged;
        let s = origins.entry(o.order_origin).or_default();
        s.0 += 1;
        s.1 += charged;
        for i in &o.items {
            let d = dishes.entry(i.name()).or_default();
            d.0 += i.quantity.max(0);
            d.1 += i.price * i.quantity.max(0);
        }
    }
    b.by_method = methods.into_iter().collect();
    b.by_method.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    b.by_type = [OrderType::Hall, OrderType::Pickup, OrderType::Delivery].into_iter().filter_map(|t| types.get(&t).map(|(n, m)| (t, *n, *m))).collect();
    b.by_origin = [Origin::Pos, Origin::Telegram, Origin::Qr, Origin::Other].into_iter().filter_map(|t| origins.get(&t).map(|(n, m)| (t, *n, *m))).collect();
    let mut top_list: Vec<(String, i64, Money)> = dishes.into_iter().filter(|(name, _)| !name.is_empty()).map(|(name, (n, m))| (name, n, m)).collect();
    top_list.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
    top_list.truncate(top);
    b.top = top_list;
    b
}

/// The cash count is off from what the till expects by more than `slack`.
pub fn cash_differs(counted: Money, expected: Option<Money>, slack: Money) -> bool {
    expected.is_some_and(|e| (counted - e).tiyin().abs() > slack.tiyin())
}

/// Uzbek banknotes and coins in use, biggest first (so'm), for counting the
/// drawer note by note.
pub const NOTES: [i64; 11] = [200_000, 100_000, 50_000, 20_000, 10_000, 5_000, 2_000, 1_000, 500, 200, 100];

/// The cash in a count of notes: (note, how many).
pub fn notes_total(counts: &[(i64, i64)]) -> Money {
    counts.iter().map(|(note, n)| Money::from_sum(*note) * (*n).max(0)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{OrderItem, PaymentLine, Ref};

    fn sum(v: i64) -> Money {
        Money::from_sum(v)
    }

    fn order(id: i64, t: OrderType, origin: Origin, total: i64, items: &[(&str, i64, i64)], pays: &[(&str, i64)]) -> Order {
        Order {
            id,
            order_type: t,
            order_origin: origin,
            status: OrderStatus::Completed,
            is_paid: true,
            total_amount: sum(total),
            cashier: Some(Ref { id: Some(7), name: Some("Dilnoza".into()), phone: None }),
            created_at: Some("2026-11-12T10:00:00+05:00".into()),
            items: items
                .iter()
                .map(|(name, qty, price)| OrderItem { product_name: Some((*name).into()), quantity: *qty, price: sum(*price), ..Default::default() })
                .collect(),
            payments: pays.iter().map(|(m, a)| PaymentLine { method: (*m).into(), amount: sum(*a) }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn breakdown_by_method_type_origin_and_dish() {
        let a = order(1, OrderType::Hall, Origin::Pos, 72_000, &[("Chizburger", 2, 36_000)], &[("CASH", 100_000)]);
        // 10 % off 50 000, half card half cash.
        let b = order(2, OrderType::Delivery, Origin::Telegram, 45_000, &[("Lavash", 1, 32_000), ("Cola", 2, 9_000)], &[("UZCARD", 20_000), ("CASH", 25_000)]);
        let c = order(3, OrderType::Hall, Origin::Pos, 36_000, &[("Chizburger", 1, 36_000)], &[("HUMO", 36_000)]);
        let list = [&a, &b, &c];
        let r = breakdown(&list, 2);
        assert_eq!(r.orders, 3);
        assert_eq!(r.charged, sum(153_000));
        assert_eq!(r.listed, sum(158_000));
        assert_eq!(r.discounts(), sum(5_000));
        assert_eq!(r.discounted, 1);
        // Cash is the rest of each bill: the 100 000 handed over for 72 000 counts 72 000.
        assert_eq!(r.by_method, vec![("CASH".to_string(), sum(97_000)), ("HUMO".to_string(), sum(36_000)), ("UZCARD".to_string(), sum(20_000))]);
        assert_eq!(r.by_method.iter().map(|m| m.1).sum::<Money>(), r.charged);
        assert_eq!(r.by_type, vec![(OrderType::Hall, 2, sum(108_000)), (OrderType::Delivery, 1, sum(45_000))]);
        assert_eq!(r.by_origin, vec![(Origin::Pos, 2, sum(108_000)), (Origin::Telegram, 1, sum(45_000))]);
        assert_eq!(r.top, vec![("Chizburger".to_string(), 3, sum(108_000)), ("Cola".to_string(), 2, sum(18_000))]);
    }

    #[test]
    fn only_the_shifts_paid_orders_count() {
        let from = time::parse("2026-11-12T08:00:00+05:00").unwrap();
        let to = time::parse("2026-11-12T22:00:00+05:00").unwrap();
        let mut o = order(1, OrderType::Hall, Origin::Pos, 10_000, &[], &[]);
        assert!(in_shift(&o, Some(7), from, to));
        assert!(!in_shift(&o, Some(8), from, to), "another cashier's order");
        assert!(in_shift(&o, None, from, to));
        o.created_at = Some("2026-11-12T07:59:00+05:00".into());
        assert!(!in_shift(&o, Some(7), from, to), "before the shift opened");
        o.created_at = Some("2026-11-12T12:00:00+05:00".into());
        o.status = OrderStatus::Cancelled;
        assert!(!in_shift(&o, Some(7), from, to), "cancelled");
        o.status = OrderStatus::Completed;
        o.is_paid = false;
        assert!(!in_shift(&o, Some(7), from, to), "unpaid");
    }

    #[test]
    fn cash_difference_and_notes() {
        assert!(!cash_differs(sum(1_940_000), Some(sum(1_940_500)), sum(1_000)));
        assert!(cash_differs(sum(1_930_000), Some(sum(1_940_000)), sum(1_000)));
        assert!(!cash_differs(sum(5), None, sum(1_000)), "nothing to compare with");
        assert_eq!(notes_total(&[(200_000, 3), (50_000, 1), (1_000, 7), (500, 2)]), sum(658_000));
        assert_eq!(notes_total(&[(100_000, -2)]), Money::ZERO);
    }
}
