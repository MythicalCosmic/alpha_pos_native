//! The owner's reports for a cafe in Istanbul (Sultan Tandir's build): the
//! business day in Istanbul time (UTC+3) and lira with kuruş. Its own test
//! binary, because the clock and the money are process-wide; every test sets
//! both first (the same values, so the order they run in does not matter).

use alpha_pos_core::Money;
use alpha_pos_core::model::{Order, OrderStatus, PaymentLine};
use alpha_pos_core::{money, time};
use alpha_pos_reports::report::{Day, scheduled_day, summarize};
use alpha_pos_reports::{format, report};

fn istanbul() {
    time::set_utc_offset(time::ISTANBUL);
    money::set_currency(money::TRY);
}

fn at(s: &str) -> i64 {
    time::parse(s).unwrap()
}

#[test]
fn the_business_day_runs_seven_to_three_istanbul_time() {
    istanbul();
    let d = Day::of(at("2026-12-23T07:00:00+03:00")).unwrap();
    assert_eq!(d.label(), "23.12.2026");
    assert_eq!(d.iso(), "2026-12-23");
    assert_eq!(Day::of(at("2026-12-24T02:59:00+03:00")), Some(d), "after midnight still counts for the day");
    assert_eq!(Day::of(at("2026-12-24T03:30:00+03:00")), None, "03:00–06:59 belongs to no day");
    // 06:30 in Istanbul is 08:30 in Tashkent: still no business day here.
    assert_eq!(Day::of(at("2026-12-24T03:30:00Z")), None);
    assert_eq!(Day::latest(at("2026-12-24T05:00:00+03:00")), d);
    assert_eq!(d.span(), (at("2026-12-23T07:00:00+03:00"), at("2026-12-24T03:00:00+03:00")));
    assert_eq!(scheduled_day(at("2026-12-24T03:15:00+03:00"), "03:10"), Some(d));
    assert_eq!(scheduled_day(at("2026-12-24T03:05:00+03:00"), "03:10"), None);
}

#[test]
fn reports_read_lira_with_kurus_and_istanbul_time() {
    istanbul();
    assert_eq!(format::money(Money(750)), "7,50 TL");
    assert_eq!(format::money(Money::from_sum(1_250)), "1\u{a0}250 TL");
    let order = |id: i64, total: i64, method: &str| Order {
        id,
        status: OrderStatus::Completed,
        is_paid: true,
        total_amount: Money(total),
        payments: vec![PaymentLine { method: method.into(), amount: Money(total) }],
        paid_at: Some("2026-12-23T10:00:00+03:00".into()),
        created_at: Some("2026-12-23T10:00:00+03:00".into()),
        ..Default::default()
    };
    let orders = [order(1, 2_500, "CASH"), order(2, 3_750, "CARD"), order(3, 1_000, "CASH")];
    let d = Day::of(at("2026-12-23T10:00:00+03:00")).unwrap();
    let s = summarize(orders.iter(), |o| report::stamp(o).and_then(Day::of) == Some(d));
    assert_eq!(s.paid, 3);
    assert_eq!(s.total, Money(7_250));
    // 72,50 / 3 = 24,1666…: to the kuruş, not to the lira.
    assert_eq!(s.average(), Money(2_417));
    let text = format::day("Bugungi savdo", d, &s);
    assert!(text.contains("72,50 TL"), "{text}");
    assert!(text.contains("Europe/Istanbul"), "{text}");
    assert!(!text.contains("so‘m") && !text.contains("Tashkent"), "{text}");
    let refs: Vec<&Order> = orders.iter().collect();
    let csv = String::from_utf8(format::csv(&refs)).unwrap();
    assert!(csv.contains(",total_try,"), "{csv}");
    assert!(csv.contains("37.50"), "{csv}");
}
