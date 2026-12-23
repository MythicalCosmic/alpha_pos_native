//! The numbers in an owner report, worked out from the till's orders.
//!
//! Rules kept from Smart POS so owners see the same figures:
//! - A business day D runs from 07:00 on D to 03:00 the next morning, the
//!   cafe's local time (`time::utc_offset`). Orders stamped 03:00–06:59
//!   belong to no business day.
//! - Sales are orders that are paid and not cancelled.
//! - Payments: non-cash tenders count first, cash gets what is left of the
//!   total (a cash tender includes the change handed back).

use alpha_pos_core::Money;
use alpha_pos_core::model::{Order, OrderStatus, OrderType};
use alpha_pos_core::time;

/// A business day, as days since 1970-01-01 in the cafe's local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(pub i64);

impl Day {
    /// The business day `unix` belongs to, if any.
    pub fn of(unix: i64) -> Option<Day> {
        let local = time::local(unix);
        let (day, hour) = (local.div_euclid(86_400), local.rem_euclid(86_400) / 3600);
        match hour {
            7.. => Some(Day(day)),
            0..=2 => Some(Day(day - 1)),
            _ => None,
        }
    }

    /// The latest business day at `now`: before 07:00 that is yesterday's.
    pub fn latest(now: i64) -> Day {
        let local = time::local(now);
        let (day, hour) = (local.div_euclid(86_400), local.rem_euclid(86_400) / 3600);
        Day(if hour < 7 { day - 1 } else { day })
    }

    /// When it starts and ends, as Unix seconds [start, end).
    pub fn span(self) -> (i64, i64) {
        let midnight = self.0 * 86_400 - time::utc_offset();
        (midnight + 7 * 3600, midnight + 86_400 + 3 * 3600)
    }

    pub fn prev(self) -> Day {
        Day(self.0 - 1)
    }

    /// "11.11.2026".
    pub fn label(self) -> String {
        time::dmy(self.0 * 86_400 - time::utc_offset() + 12 * 3600)
    }

    /// "2026-11-11", for files and settings.
    pub fn iso(self) -> String {
        let d = self.label();
        let p: Vec<&str> = d.split('.').collect();
        format!("{}-{}-{}", p[2], p[1], p[0])
    }
}

/// The completed business day to send the daily report for at `now`, once
/// the owner's time ("03:10") has passed; None before 03:00 or before it.
pub fn scheduled_day(now: i64, daily_time: &str) -> Option<Day> {
    let (h, m) = daily_time.split_once(':')?;
    let (h, m): (i64, i64) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    if !(3..=23).contains(&h) || !(0..=59).contains(&m) {
        return None;
    }
    let local = time::local(now);
    let (day, secs) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    if secs < 3 * 3600 || secs < h * 3600 + m * 60 {
        return None;
    }
    Some(Day(day - 1))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub key: String,
    pub label: String,
    pub orders: i64,
    pub total: Money,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub paid: i64,
    pub total: Money,
    pub cancelled: i64,
    pub cashiers: Vec<Row>,
    pub payments: Vec<Row>,
    pub types: Vec<Row>,
    /// First and last paid order, for a cashier's active hours.
    pub first: Option<i64>,
    pub last: Option<i64>,
}

impl Summary {
    /// The average ticket: whole so'm, or to the kuruş where the cafe's
    /// money shows its hundredths.
    pub fn average(&self) -> Money {
        if self.paid <= 0 {
            return Money::ZERO;
        }
        if alpha_pos_core::money::currency().cents {
            Money((self.total.tiyin() as f64 / self.paid as f64).round() as i64)
        } else {
            Money::from_sum(((self.total.tiyin() / 100) as f64 / self.paid as f64).round() as i64)
        }
    }
}

/// When an order counts: its payment time, else its creation time.
pub fn stamp(order: &Order) -> Option<i64> {
    order.paid_at.as_deref().or(order.created_at.as_deref()).and_then(time::parse)
}

fn is_sale(o: &Order) -> bool {
    o.is_paid && o.status != OrderStatus::Cancelled
}

/// The figures of the orders `wanted` keeps.
pub fn summarize<'a>(orders: impl IntoIterator<Item = &'a Order>, wanted: impl Fn(&Order) -> bool) -> Summary {
    let mut s = Summary::default();
    for o in orders.into_iter().filter(|o| wanted(o)) {
        if o.status == OrderStatus::Cancelled {
            s.cancelled += 1;
            continue;
        }
        if !is_sale(o) {
            continue;
        }
        s.paid += 1;
        s.total += o.total_amount;
        if let Some(t) = stamp(o) {
            s.first = Some(s.first.map_or(t, |f| f.min(t)));
            s.last = Some(s.last.map_or(t, |l| l.max(t)));
        }
        let (id, name) = cashier(o);
        add(&mut s.cashiers, &id, &name, 1, o.total_amount);
        for (method, amount) in split_payments(o) {
            add(&mut s.payments, &method, &method_label(&method), 1, amount);
        }
        let (key, label) = type_key(o.order_type);
        add(&mut s.types, key, label, 1, o.total_amount);
    }
    s.cashiers.sort_by(|a, b| b.total.cmp(&a.total).then(b.orders.cmp(&a.orders)).then(a.label.cmp(&b.label)));
    s.payments.sort_by_key(|r| std::cmp::Reverse(r.total));
    s.types.sort_by_key(|r| std::cmp::Reverse(r.total));
    s
}

fn add(rows: &mut Vec<Row>, key: &str, label: &str, orders: i64, total: Money) {
    match rows.iter_mut().find(|r| r.key == key) {
        Some(r) => {
            r.orders += orders;
            r.total += total;
        }
        None => rows.push(Row { key: key.into(), label: label.into(), orders, total }),
    }
}

/// Who took the money (else who made the order).
pub fn cashier(o: &Order) -> (String, String) {
    match &o.cashier {
        Some(c) => (
            c.id.map_or_else(|| c.name.clone().unwrap_or_default(), |id| id.to_string()),
            c.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Nomaʼlum kassir".into()),
        ),
        None => ("?".into(), "Nomaʼlum kassir".into()),
    }
}

/// The order's total split by method: non-cash first, cash the remainder.
pub fn split_payments(o: &Order) -> Vec<(String, Money)> {
    let mut left = o.total_amount;
    let mut out: Vec<(String, Money)> = Vec::new();
    let take = |amount: Money, left: &mut Money| {
        let part = if amount < *left { amount } else { *left };
        *left -= part;
        part
    };
    for p in o.payments.iter().filter(|p| p.method != "CASH") {
        let part = take(p.amount, &mut left);
        if part > Money::ZERO {
            out.push((p.method.clone(), part));
        }
    }
    for p in o.payments.iter().filter(|p| p.method == "CASH") {
        let part = take(p.amount, &mut left);
        if part > Money::ZERO {
            out.push(("CASH".into(), part));
        }
    }
    if left > Money::ZERO {
        out.push(("UNKNOWN".into(), left));
    }
    out
}

pub fn method_label(code: &str) -> String {
    match code {
        "CASH" => "Naqd",
        "UZCARD" => "Uzcard",
        "HUMO" => "Humo",
        "PAYME" => "Payme",
        "CARD" => "Karta",
        "UNKNOWN" => "Nomaʼlum",
        other => other,
    }
    .to_string()
}

fn type_key(t: OrderType) -> (&'static str, &'static str) {
    match t {
        OrderType::Hall => ("HALL", "Zalda"),
        OrderType::Pickup => ("PICKUP", "Olib ketish"),
        OrderType::Delivery => ("DELIVERY", "Yetkazib berish"),
    }
}

pub fn status_label(o: &Order) -> &'static str {
    match (o.status, o.is_paid) {
        (OrderStatus::Cancelled, _) => "Bekor qilingan",
        (_, true) => "Toʻlangan",
        _ => "Toʻlanmagan",
    }
}

/// Whether the order belongs to business day `day`.
pub fn on_day(o: &Order, day: Day) -> bool {
    stamp(o).and_then(Day::of) == Some(day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alpha_pos_core::model::{PaymentLine, Ref};

    fn order(id: i64, at: &str, total: i64, paid: bool, status: OrderStatus, pays: &[(&str, i64)], who: &str) -> Order {
        Order {
            id,
            status,
            is_paid: paid,
            total_amount: Money::from_sum(total),
            payments: pays.iter().map(|(m, a)| PaymentLine { method: (*m).into(), amount: Money::from_sum(*a) }).collect(),
            cashier: Some(Ref { id: Some(who.len() as i64), name: Some(who.into()), phone: None }),
            paid_at: Some(at.into()),
            created_at: Some(at.into()),
            ..Default::default()
        }
    }

    #[test]
    fn the_business_day_runs_from_seven_to_three() {
        let at = |s: &str| time::parse(s).unwrap();
        let d = Day::of(at("2026-11-11T07:00:00+05:00")).unwrap();
        assert_eq!(d.label(), "11.11.2026");
        assert_eq!(Day::of(at("2026-11-12T02:59:00+05:00")), Some(d), "after midnight still counts for the day");
        assert_eq!(Day::of(at("2026-11-12T03:30:00+05:00")), None, "03:00–06:59 belongs to no day");
        assert_eq!(Day::latest(at("2026-11-12T05:00:00+05:00")), d);
        assert_eq!(d.span(), (at("2026-11-11T07:00:00+05:00"), at("2026-11-12T03:00:00+05:00")));
        assert_eq!(d.iso(), "2026-11-11");
        assert_eq!(scheduled_day(at("2026-11-12T03:15:00+05:00"), "03:10"), Some(d));
        assert_eq!(scheduled_day(at("2026-11-12T03:05:00+05:00"), "03:10"), None);
        assert_eq!(scheduled_day(at("2026-11-12T01:00:00+05:00"), "03:10"), None);
    }

    #[test]
    fn sales_count_paid_orders_and_cash_net_of_change() {
        let orders = vec![
            order(1, "2026-11-11T12:00:00+05:00", 73_000, true, OrderStatus::Completed, &[("CASH", 100_000)], "Dilnoza"),
            order(2, "2026-11-11T13:00:00+05:00", 50_000, true, OrderStatus::Ready, &[("UZCARD", 20_000), ("CASH", 50_000)], "Aziz"),
            order(3, "2026-11-11T14:00:00+05:00", 30_000, false, OrderStatus::Preparing, &[], "Aziz"),
            order(4, "2026-11-11T15:00:00+05:00", 40_000, true, OrderStatus::Cancelled, &[("CASH", 40_000)], "Aziz"),
        ];
        let s = summarize(&orders, |_| true);
        assert_eq!((s.paid, s.total, s.cancelled), (2, Money::from_sum(123_000), 1));
        assert_eq!(s.average(), Money::from_sum(61_500));
        let cash = s.payments.iter().find(|r| r.key == "CASH").unwrap();
        assert_eq!(cash.total, Money::from_sum(103_000), "73 000 + 30 000, the change left out");
        assert_eq!(s.payments.iter().find(|r| r.key == "UZCARD").unwrap().total, Money::from_sum(20_000));
        assert_eq!(s.cashiers[0].label, "Dilnoza");
    }
}
