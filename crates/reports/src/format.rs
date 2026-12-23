//! The owner's messages, in Telegram HTML, word for word as Smart POS sent
//! them so nothing changes for the owner.

use alpha_pos_core::model::Order;
use alpha_pos_core::{Money, time};

use crate::report::{self, Day, Row, Summary};

/// Telegram refuses longer messages.
pub const LIMIT: usize = 4096;

pub fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "125 000 so‘m" (whole so'm), or "7,50 TL" where the cafe's money shows
/// its hundredths (`alpha_pos_core::money::currency`).
pub fn money(m: Money) -> String {
    let currency = alpha_pos_core::money::currency();
    let shown = if currency.cents { m } else { Money::from_sum((m.tiyin() + 50).div_euclid(100)) };
    format!("{} {}", shown.display(), currency.word)
}

/// An amount in the CSV: whole so'm ("25000"), or lira with kuruş ("7.50").
fn csv_amount(m: Money) -> String {
    if alpha_pos_core::money::currency().cents { m.to_wire() } else { (m.tiyin() / 100).to_string() }
}

fn count(n: i64) -> String {
    format!("{} ta", Money::from_sum(n.max(0)).display())
}

fn cashier_rows(lines: &mut Vec<String>, cashiers: &[Row]) {
    if cashiers.is_empty() {
        lines.push("Buyurtma yaratgan kassir yo‘q.".into());
        return;
    }
    for (i, c) in cashiers.iter().enumerate() {
        lines.push(format!("{}. <b>{}</b> — {} · {}", i + 1, esc(&c.label), count(c.orders), money(c.total)));
    }
}

fn breakdown(lines: &mut Vec<String>, heading: &str, rows: &[Row]) {
    if rows.is_empty() {
        return;
    }
    lines.push(String::new());
    lines.push(format!("<b>{heading}</b>"));
    for r in rows {
        lines.push(format!("• {} · {} · {}", esc(&r.label), count(r.orders), money(r.total)));
    }
}

fn totals(lines: &mut Vec<String>, s: &Summary) {
    lines.push(format!("🧾 To‘langan buyurtmalar: <b>{}</b>", count(s.paid)));
    lines.push(format!("💰 Savdo: <b>{}</b>", money(s.total)));
    lines.push(format!("📈 O‘rtacha chek: <b>{}</b>", money(s.average())));
}

/// A day: who worked, the totals, payments and order types.
pub fn day(title: &str, day: Day, s: &Summary) -> String {
    let mut lines = vec![format!("<b>📊 {} — {}</b>", esc(title), day.label())];
    lines.push(format!("<i>07:00–03:00 · {}</i>", time::zone_name()));
    lines.push(String::new());
    lines.push(format!("<b>👥 Bugun ishlagan kassirlar ({})</b>", s.cashiers.len()));
    cashier_rows(&mut lines, &s.cashiers);
    lines.push(String::new());
    lines.push("<b>Jami</b>".into());
    totals(&mut lines, s);
    lines.push(format!("❌ Bekor qilingan: <b>{}</b>", count(s.cancelled)));
    breakdown(&mut lines, "💳 To‘lovlar", &s.payments);
    breakdown(&mut lines, "🍽 Buyurtma turlari", &s.types);
    lines.join("\n")
}

/// One cashier's day.
pub fn cashier(name: &str, day: Day, s: &Summary) -> String {
    let mut lines = vec![format!("<b>👤 {}</b>", esc(name)), format!("<i>{}</i>", day.label()), String::new()];
    totals(&mut lines, s);
    if let (Some(a), Some(b)) = (s.first, s.last) {
        lines.push(format!("🕒 Faollik: <b>{}–{}</b>", time::hm(a), time::hm(b)));
    }
    breakdown(&mut lines, "💳 To‘lovlar", &s.payments);
    breakdown(&mut lines, "🍽 Buyurtma turlari", &s.types);
    lines.join("\n")
}

/// Seven days: totals, each day, cashiers.
pub fn week(first: Day, last: Day, all: &Summary, days: &[(Day, Summary)]) -> String {
    let mut lines = vec!["<b>📅 7 kunlik savdo</b>".to_string(), format!("<i>{}–{}</i>", first.label(), last.label()), String::new()];
    totals(&mut lines, all);
    lines.push(String::new());
    lines.push("<b>Kunlar bo‘yicha</b>".into());
    for (d, s) in days {
        lines.push(format!("• {} — {} · {}", d.label(), count(s.paid), money(s.total)));
    }
    if !all.cashiers.is_empty() {
        lines.push(String::new());
        lines.push(format!("<b>👥 Kassirlar ({})</b>", all.cashiers.len()));
        cashier_rows(&mut lines, &all.cashiers);
    }
    lines.join("\n")
}

/// A page of the day's orders, newest first.
pub fn orders(title: &str, page: &[&Order], number: usize, pages: usize, total: usize) -> String {
    let mut lines = vec![format!("<b>🧾 {}</b>", esc(title))];
    if page.is_empty() {
        lines.push(String::new());
        lines.push("Buyurtmalar topilmadi.".into());
    }
    for (i, o) in page.iter().enumerate() {
        let when = report::stamp(o).map(time::hm).unwrap_or_default();
        let (_, who) = report::cashier(o);
        let kind = match o.order_type {
            alpha_pos_core::model::OrderType::Hall => "Zalda",
            alpha_pos_core::model::OrderType::Pickup => "Olib ketish",
            alpha_pos_core::model::OrderType::Delivery => "Yetkazib berish",
        };
        let method = report::split_payments(o).into_iter().max_by_key(|p| p.1).map(|p| report::method_label(&p.0));
        lines.push(String::new());
        lines.push(format!("<b>{}. #{}</b> · {when} · {} · {kind}", (number - 1) * PAGE + i + 1, esc(&o.number()), esc(&who)));
        let mut second = money(o.total_amount);
        if let Some(m) = method.filter(|_| o.is_paid) {
            second.push_str(&format!(" · {m}"));
        }
        second.push_str(&format!(" · {}", report::status_label(o)));
        lines.push(second);
    }
    lines.push(String::new());
    lines.push(format!("<i>Sahifa {number}/{pages} · jami {total}</i>"));
    lines.join("\n")
}

/// Orders on one page of /orders.
pub const PAGE: usize = 15;

pub fn help() -> String {
    [
        "<b>Alpha POS hisobotlari</b>",
        "",
        "/today — bugungi savdo va kassirlar",
        "/yesterday — kecha yakunlangan savdo",
        "/week — oxirgi 7 kun",
        "/cashiers — kassirlar bo‘yicha natija",
        "/orders — bugungi barcha buyurtmalar",
        "/export — bugungi buyurtmalarni CSV fayl qilib olish",
        "/status — kassa bilan aloqa",
        "/help — ushbu yordam",
        "",
        "<i>Savdo: to‘langan va hozir bekor qilinmagan buyurtmalar.</i>",
    ]
    .join("\n")
}

/// The day's orders as CSV (Excel opens it; a BOM keeps Cyrillic right).
pub fn csv(orders: &[&Order]) -> Vec<u8> {
    // A text cell that starts like a formula is opened by Excel as one: a
    // quote in front keeps it text (a cashier named "=HYPERLINK(…)").
    let cell = |s: &str| {
        let safe = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() };
        format!("\"{}\"", safe.replace('"', "\"\""))
    };
    let total = format!("total_{}", alpha_pos_core::money::currency().code.to_lowercase());
    let mut out = format!("\u{feff}order_id,display_id,created_at,paid_at,status,is_paid,{total},cashier,order_type,payments\n");
    for o in orders {
        let payments: Vec<String> = report::split_payments(o).into_iter().map(|(m, a)| format!("{m}:{}", csv_amount(a))).collect();
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            o.id,
            cell(&o.number()),
            cell(o.created_at.as_deref().unwrap_or("")),
            cell(o.paid_at.as_deref().unwrap_or("")),
            report::status_label(o),
            o.is_paid,
            csv_amount(o.total_amount),
            cell(&report::cashier(o).1),
            cell(&format!("{:?}", o.order_type).to_uppercase()),
            cell(&payments.join(" ")),
        ));
    }
    out.into_bytes()
}

/// Splits a long message at line breaks so each part fits Telegram.
pub fn chunks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in text.split('\n') {
        if current.chars().count() + line.chars().count() + 1 > LIMIT && !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_reads_like_the_old_reports() {
        assert_eq!(money(Money::from_sum(1_250_000)), "1\u{a0}250\u{a0}000 so‘m");
        assert_eq!(esc("<b>&"), "&lt;b&gt;&amp;");
        let long = "x".repeat(3000);
        assert_eq!(chunks(&format!("{long}\n{long}")).len(), 2);
    }
}
