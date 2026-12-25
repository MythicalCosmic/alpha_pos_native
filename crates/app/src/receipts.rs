//! What the printers print, as device-independent documents: the customer
//! receipt, the bill before payment, kitchen tickets and the shift report.
//! Each printer turns a document into its own bytes (`alpha_pos_print`), so
//! these layouts look the same on every model.

use alpha_pos_core::model::{Expense, Order, OrderItem, OrderStatus, OrderType, Origin, PaymentMethod, Shift};
use alpha_pos_core::report::Breakdown;
use alpha_pos_core::tender::CASH;
use alpha_pos_core::{Money, time};
use alpha_pos_print::{Cell, Doc, Gray, Rule, Style};

use crate::config::ReceiptDesign;
use crate::i18n::tr;

/// What a receipt needs besides the order.
pub struct Context<'a> {
    pub design: &'a ReceiptDesign,
    pub methods: &'a [PaymentMethod],
    pub logo: Option<&'a Gray>,
    /// Cash change handed back (known only right after payment).
    pub change: Option<Money>,
    /// A Smart Coin member is on the order.
    pub member: bool,
}

/// The customer receipt of a paid order (or the bill of an unpaid one), as
/// the old till printed it: the logo across the paper, two quiet lines of
/// facts, a delivery's phone and address large, one line per dish, a heavy
/// total, then the order number big at the bottom.
pub fn receipt(order: &Order, ctx: &Context) -> Doc {
    let mut doc = Doc::new();
    header(&mut doc, ctx);
    meta(&mut doc, order);
    if order.status == OrderStatus::Cancelled {
        doc.space(4);
        doc.text(tr("BEKOR QILINGAN", "ОТМЕНЁН", "CANCELLED").to_string(), Style::NORMAL.large().heavy().center().inverted());
    }
    if order.order_type == OrderType::Delivery {
        delivery(&mut doc, order);
    }
    doc.rule(Rule::Dashed);
    lines(&mut doc, &order.items);
    totals(&mut doc, order);
    if order.is_paid {
        payments(&mut doc, order, ctx);
    } else {
        doc.space(4);
        doc.text(tr("TOʻLANMAGAN", "НЕ ОПЛАЧЕН", "NOT PAID YET").to_string(), Style::NORMAL.bold().center());
    }
    footer(&mut doc, order, ctx);
    doc
}

/// A receipt for an order that came from the Telegram app: the same
/// receipt with where it goes and who ordered it on top.
pub fn online_receipt(order: &Order, ctx: &Context) -> Doc {
    let mut doc = Doc::new();
    doc.text("TELEGRAM", Style::NORMAL.small().bold().center());
    if order.priority() {
        doc.text(tr("⚡ NAVBATSIZ", "⚡ БЕЗ ОЧЕРЕДИ", "⚡ PRIORITY").to_string(), Style::NORMAL.large().heavy().center().inverted());
    }
    doc.append(&receipt(order, ctx));
    doc
}

/// The kitchen ticket for the lines `wanted` picks (one station's dishes).
/// None when the station has nothing to cook in this order.
/// A kitchen ticket. `added`: only what was added to an order the kitchen
/// already has, marked as such.
pub fn kitchen(order: &Order, station: &str, wanted: &dyn Fn(&OrderItem) -> bool, added: bool) -> Option<Doc> {
    let items: Vec<&OrderItem> = order.items.iter().filter(|i| wanted(i)).collect();
    if items.is_empty() {
        return None;
    }
    let mut doc = Doc::new();
    let head = if station.trim().is_empty() { tr("OSHXONA", "КУХНЯ", "KITCHEN").to_string() } else { station.to_uppercase() };
    doc.text(head, Style::NORMAL.small().bold().center());
    doc.text(format!("#{}", order.number()), Style::NORMAL.xlarge().heavy().center().inverted());
    if added {
        doc.text(tr("+ QOʻSHIMCHA", "+ ДОБАВКА", "+ ADDED").to_string(), Style::NORMAL.large().heavy().center());
    }
    if order.priority() {
        doc.text(tr("⚡ NAVBATSIZ", "⚡ БЕЗ ОЧЕРЕДИ", "⚡ PRIORITY").to_string(), Style::NORMAL.large().heavy().center());
    }
    let when = order.created_at.as_deref().and_then(time::parse).map(time::hm).unwrap_or_default();
    doc.text(format!("{} · {when}", kind_label(order.order_type)), Style::NORMAL.large().bold().center());
    doc.rule(Rule::Thick);
    for item in items {
        doc.row(vec![Cell::fit(format!("{} ×", item.quantity)).heavy(), Cell::fill(item.name()).heavy()], Style::NORMAL.large());
        let note = item.detail.as_deref().unwrap_or("").trim();
        if !note.is_empty() {
            doc.row(vec![Cell::fit("    "), Cell::fill(note.to_string())], Style::NORMAL.bold());
        }
        doc.space(4);
    }
    doc.rule(Rule::Thick);
    if let Some(note) = order.description.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        doc.text(format!("{}: {note}", tr("Izoh", "Комментарий", "Note")), Style::NORMAL.bold());
    }
    if let Some(cashier) = order.cashier.as_ref().and_then(|c| c.name.clone()) {
        doc.text(format!("{}: {cashier}", tr("Kassir", "Кассир", "Cashier")), Style::NORMAL.small());
    }
    Some(doc)
}

/// X: the shift is still open (a look at the day so far). Z: the closing
/// report, with the count and the difference, signed by the cashier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    X,
    Z,
}

/// Everything a shift report prints.
pub struct ShiftReport<'a> {
    pub kind: ReportKind,
    pub shift: &'a Shift,
    pub expenses: &'a [Expense],
    /// The count per method (Z).
    pub counted: &'a [(String, Money)],
    /// What the till expected in cash when the count was made (Z), or now
    /// (X, managers only: cashiers count blind).
    pub expected_cash: Option<Money>,
    /// The cashier's note at close.
    pub note: &'a str,
    /// Times the cash was counted again because it did not match.
    pub recounts: u32,
    /// Worked out from the shift's paid orders, when they could be read.
    pub breakdown: Option<&'a Breakdown>,
    /// Who printed it.
    pub printed_by: &'a str,
}

/// The shift report: the till's totals, the breakdown by method, order type
/// and source, the pay-outs, the cash drawer (expected, counted, difference),
/// the best sellers and the signatures.
pub fn shift_report(r: &ShiftReport, design: &ReceiptDesign, methods: &[PaymentMethod]) -> Doc {
    let shift = r.shift;
    let money = |m: Option<Money>| m.map_or_else(|| "—".to_string(), |m| m.display());
    let section = |doc: &mut Doc, title: String| {
        doc.rule(Rule::Dashed);
        doc.text(title, Style::NORMAL.bold());
    };
    let mut doc = Doc::new();
    if !design.title.trim().is_empty() {
        doc.text(design.title.to_uppercase(), Style::NORMAL.large().heavy().center());
    }
    let (title, sub) = match r.kind {
        ReportKind::X => (
            tr("X HISOBOT", "X-ОТЧЁТ", "X REPORT"),
            tr("Smena ochiq — hisobot smenani yopmaydi", "Смена открыта — отчёт её не закрывает", "The shift stays open"),
        ),
        ReportKind::Z => (tr("Z HISOBOT", "Z-ОТЧЁТ", "Z REPORT"), tr("Smena yopildi", "Смена закрыта", "The shift is closed")),
    };
    doc.text(title.to_string(), Style::NORMAL.large().heavy().center().inverted());
    doc.text(sub.to_string(), Style::NORMAL.small().center());
    doc.space(6);

    // The shift.
    doc.pair(tr("Smena", "Смена", "Shift").to_string(), format!("#{}", shift.id), Style::NORMAL.bold());
    if let Some(name) = shift.user.as_ref().and_then(|u| u.name.clone()).filter(|n| !n.trim().is_empty()) {
        doc.pair(tr("Kassir", "Кассир", "Cashier").to_string(), name, Style::NORMAL);
    }
    let started = shift.start_time.as_deref().and_then(time::parse);
    let ended = shift.end_time.as_deref().and_then(time::parse);
    let stamp = |t: Option<i64>| t.map(|t| format!("{} {}", time::dmy(t), time::hm(t))).unwrap_or_else(|| "—".into());
    doc.pair(tr("Ochildi", "Открыта", "Opened").to_string(), stamp(started), Style::NORMAL);
    if r.kind == ReportKind::Z {
        doc.pair(tr("Yopildi", "Закрыта", "Closed").to_string(), stamp(ended.or(Some(time::now()))), Style::NORMAL);
    }
    let minutes = shift.duration_minutes.or_else(|| started.map(|s| (ended.unwrap_or_else(time::now) - s).max(0) / 60));
    if let Some(m) = minutes {
        doc.pair(tr("Davomiyligi", "Длительность", "Length").to_string(), duration(m), Style::NORMAL);
    }

    // Sales.
    section(&mut doc, tr("SAVDO", "ПРОДАЖИ", "SALES").to_string());
    doc.pair(tr("Tushum", "Выручка", "Revenue").to_string(), money(shift.total_revenue), Style::NORMAL.large().heavy());
    doc.pair(tr("Buyurtmalar", "Заказы", "Orders").to_string(), shift.total_orders.map_or("—".into(), |n| n.to_string()), Style::NORMAL);
    doc.pair(tr("Oʻrtacha chek", "Средний чек", "Average ticket").to_string(), money(shift.avg_ticket.map(crate::brand::shown)), Style::NORMAL);
    if let Some(n) = shift.items_sold {
        doc.pair(tr("Sotilgan taomlar", "Продано блюд", "Dishes sold").to_string(), n.to_string(), Style::NORMAL);
    }
    if let Some(peak) = shift.peak_hour.as_deref().filter(|p| !p.is_empty()) {
        doc.pair(tr("Eng band soat", "Пиковый час", "Busiest hour").to_string(), peak.replace('-', "–"), Style::NORMAL);
    }
    if let Some(b) = r.breakdown.filter(|b| b.discounted > 0) {
        doc.pair(format!("{} ({})", tr("Chegirmalar", "Скидки", "Discounts"), b.discounted), (-b.discounts()).display(), Style::NORMAL);
    }
    let cancelled = match (shift.cancelled_count, shift.cancelled_amount) {
        (Some(n), Some(a)) if n > 0 => format!("{n} · {}", a.display()),
        (Some(n), _) => n.to_string(),
        _ => "—".into(),
    };
    doc.pair(tr("Bekor / qaytarilgan", "Отмены / возвраты", "Cancelled / refunded").to_string(), cancelled, Style::NORMAL);

    // Payments: the till's totals, card types from the orders.
    section(&mut doc, tr("TOʻLOVLAR", "ОПЛАТЫ", "PAYMENTS").to_string());
    doc.pair(tr("Naqd", "Наличные", "Cash").to_string(), money(shift.cash_collected), Style::NORMAL);
    doc.pair(tr("Kartalar", "Карты", "Cards").to_string(), money(shift.card_collected), Style::NORMAL);
    if let Some(b) = r.breakdown {
        for (code, amount) in b.by_method.iter().filter(|(c, _)| is_card(c)) {
            doc.pair(format!("  {}", method_label(code, methods)), amount.display(), Style::NORMAL.small());
        }
    }
    // Payme is Uzbek: Sultan Tandir in Istanbul takes cash and card only.
    if crate::brand::payme() {
        doc.pair("Payme", money(shift.payme_collected), Style::NORMAL);
    }

    if let Some(b) = r.breakdown.filter(|b| b.orders > 0) {
        section(&mut doc, tr("BUYURTMA TURLARI", "ТИПЫ ЗАКАЗОВ", "ORDER TYPES").to_string());
        for (t, n, amount) in &b.by_type {
            doc.row(three(kind_label(*t), n.to_string(), amount.display()), Style::NORMAL);
        }
        if b.by_origin.len() > 1 {
            section(&mut doc, tr("QAYERDAN", "ОТКУДА", "WHERE FROM").to_string());
            for (o, n, amount) in &b.by_origin {
                doc.row(three(origin_label(*o), n.to_string(), amount.display()), Style::NORMAL);
            }
        }
    }

    // Money paid out of the drawer.
    section(&mut doc, tr("XARAJATLAR", "РАСХОДЫ", "PAID OUT").to_string());
    let mut paid_out: Vec<&Expense> = r.expenses.iter().collect();
    paid_out.sort_by_key(|e| e.created_at.as_deref().and_then(time::parse).unwrap_or(e.id));
    for e in paid_out {
        let what = e.category.clone().or(e.comment.clone()).unwrap_or_else(|| tr("Xarajat", "Расход", "Expense").to_string());
        let at = e.created_at.as_deref().and_then(time::parse).map(|t| format!("{} ", time::hm(t))).unwrap_or_default();
        doc.pair(format!("{at}{what}"), (-e.amount).display(), Style::NORMAL.small());
        if let Some(to) = e.recipient_user.clone().or(e.recipient_supplier.clone()) {
            doc.text(format!("   → {to}"), Style::NORMAL.small());
        }
    }
    doc.pair(tr("Jami", "Итого", "Total").to_string(), shift.expenses_total.map_or("0".into(), |m| (-m).display()), Style::NORMAL.bold());

    // The drawer.
    let counted_cash = r.counted.iter().find(|c| c.0 == CASH).map(|c| c.1);
    if r.kind == ReportKind::Z || r.expected_cash.is_some() {
        section(&mut doc, tr("KASSA (NAQD)", "КАССА (НАЛИЧНЫЕ)", "CASH DRAWER").to_string());
        doc.pair(tr("Kutilgan", "Ожидалось", "Expected").to_string(), money(r.expected_cash), Style::NORMAL);
        if r.kind == ReportKind::Z {
            doc.pair(tr("Sanalgan", "Пересчитано", "Counted").to_string(), money(counted_cash), Style::NORMAL);
            if let (Some(c), Some(e)) = (counted_cash, r.expected_cash) {
                let d = c - e;
                let word = if d > Money::ZERO {
                    tr("ortiqcha", "излишек", "over")
                } else if d < Money::ZERO {
                    tr("kam", "недостача", "short")
                } else {
                    tr("toʻgʻri", "сходится", "exact")
                };
                let shown = if d > Money::ZERO { format!("+{}", d.display()) } else { d.display() };
                doc.pair(format!("{} ({word})", tr("FARQ", "РАЗНИЦА", "DIFFERENCE")), shown, Style::NORMAL.large().heavy());
            }
            if r.recounts > 0 {
                doc.text(format!("{}: {}", tr("Qayta sanaldi", "Пересчитано заново", "Counted again"), r.recounts), Style::NORMAL.small());
            }
        }
    }
    if r.kind == ReportKind::Z {
        let others: Vec<&(String, Money)> = r.counted.iter().filter(|c| c.0 != CASH).collect();
        if !others.is_empty() {
            section(&mut doc, tr("SANALGAN (BOSHQA)", "ПЕРЕСЧИТАНО (ПРОЧЕЕ)", "COUNTED (OTHER)").to_string());
            for (code, amount) in &others {
                doc.pair(method_label(code, methods), amount.display(), Style::NORMAL);
            }
            let cards: Money = others.iter().filter(|c| is_card(&c.0)).map(|c| c.1).sum();
            if let Some(expected) = shift.card_collected.filter(|_| others.iter().any(|c| is_card(&c.0))) {
                doc.pair(
                    format!("{} ({})", tr("Kartalar farqi", "Разница по картам", "Cards difference"), tr("terminal", "терминал", "terminal")),
                    (cards - expected).display(),
                    Style::NORMAL.bold(),
                );
            }
        }
        if !r.note.trim().is_empty() {
            doc.rule(Rule::Dashed);
            doc.text(format!("{}: {}", tr("Izoh", "Комментарий", "Note"), r.note.trim()), Style::NORMAL);
        }
    }

    // The best sellers.
    if let Some(b) = r.breakdown.filter(|b| !b.top.is_empty()) {
        section(&mut doc, tr("KOʻP SOTILGAN", "ХИТЫ ПРОДАЖ", "BEST SELLERS").to_string());
        for (i, (name, n, amount)) in b.top.iter().enumerate() {
            doc.row(three(format!("{}. {name}", i + 1), format!("×{n}"), amount.display()), Style::NORMAL.small());
        }
    }

    doc.space(24);
    if r.kind == ReportKind::Z {
        doc.text(format!("{}: ____________________", tr("Kassir", "Кассир", "Cashier")), Style::NORMAL);
        doc.space(20);
        doc.text(format!("{}: ____________________", tr("Menejer", "Менеджер", "Manager")), Style::NORMAL);
        doc.space(8);
    }
    if !r.printed_by.trim().is_empty() {
        doc.text(format!("{}: {}", tr("Chop etdi", "Напечатал", "Printed by"), r.printed_by.trim()), Style::NORMAL.small().center());
    }
    let now = time::now();
    doc.text(format!("{} {}", time::dmy(now), time::hm(now)), Style::NORMAL.small().center());
    doc
}

/// "Name ...... 12 ...... 340 000": a name, a count and an amount.
fn three(name: String, count: String, amount: String) -> Vec<Cell> {
    vec![Cell::fill(name), Cell::fit(count).right(), Cell::percent(amount, 34).right().bold()]
}

fn is_card(code: &str) -> bool {
    matches!(code, "UZCARD" | "HUMO" | "CARD")
}

/// "13 h 28 min".
fn duration(minutes: i64) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    let (hs, ms) = (tr("soat", "ч", "h"), tr("daq", "мин", "min"));
    if h > 0 { format!("{h} {hs} {m} {ms}") } else { format!("{m} {ms}") }
}

fn origin_label(o: Origin) -> String {
    match o {
        Origin::Pos => tr("Kassa", "Касса", "Till").to_string(),
        Origin::Telegram => "Telegram".to_string(),
        Origin::Qr => tr("QR menyu", "QR-меню", "QR menu").to_string(),
        Origin::Other => tr("Boshqa", "Другое", "Other").to_string(),
    }
}

/// A sample paid order, for the receipt designer's preview.
pub fn sample_order() -> Order {
    let item = |id: i64, name: &str, qty: i64, price: Money| OrderItem {
        id,
        product_name: Some(name.into()),
        quantity: qty,
        price,
        ..Default::default()
    };
    let som = Money::from_sum;
    // The cafe's own kind of order (Şehir Cafe's menu at Şehir; a bakery in
    // Istanbul, in lira with placeholder prices, one with kuruş; another
    // brand pack's: by its money).
    use crate::brand::Kit;
    let items = match crate::brand::flavour() {
        Some(Kit::Shehir) => vec![item(1, "Lavash Tandir", 2, som(38_000)), item(2, "Fri", 1, som(15_000)), item(3, "Milliy Cola 0.5 L", 1, som(8_000))],
        Some(Kit::Sultan) => vec![item(1, "Non 1", 4, som(25)), item(2, "Somsa 1", 3, som(30)), item(3, "Choy", 1, Money(750))],
        None if crate::brand::cents() => vec![item(1, "Lavash", 2, som(12)), item(2, "Fri", 1, som(6)), item(3, "Cola 0,5 l", 1, Money(450))],
        Some(Kit::SmartFood) | None => {
            vec![item(1, "Lavash tovuqli katta", 2, som(32_000)), item(2, "Kartoshka fri", 1, som(18_000)), item(3, "Coca-Cola 0,5 l", 1, som(14_000))]
        }
    };
    let total: Money = items.iter().map(|i| i.price * i.quantity).sum();
    Order {
        id: 1,
        display_id: Some(serde_json::json!(128)),
        order_type: OrderType::Pickup,
        order_origin: Origin::Pos,
        status: OrderStatus::Completed,
        is_paid: true,
        phone_number: Some(
            match crate::phone::plan() {
                crate::phone::TURKEY => "905321234567",
                crate::phone::UZBEKISTAN => "998901234567",
                _ => "491711234567",
            }
            .into(),
        ),
        total_amount: total,
        items,
        payments: vec![alpha_pos_core::model::PaymentLine { method: "CASH".into(), amount: total }],
        cashier: Some(alpha_pos_core::model::Ref { id: Some(1), name: Some("Dilnoza".into()), phone: None }),
        // 12:40 today, the cafe's local time.
        created_at: Some(format!("{}T12:40:00{}", time::iso_date(time::now()), time::offset_suffix())),
        ..Default::default()
    }
}

// --- pieces -------------------------------------------------------------------

fn header(doc: &mut Doc, ctx: &Context) {
    let d = ctx.design;
    if let Some(logo) = ctx.logo.filter(|_| d.logo) {
        doc.image(logo.clone(), 92, alpha_pos_print::Align::Center);
        doc.space(8);
    } else if !d.title.trim().is_empty() {
        doc.text(d.title.to_uppercase(), Style::NORMAL.xlarge().heavy().center());
    }
    for line in d.lines.lines().map(str::trim).filter(|l| !l.is_empty()) {
        doc.text(line.to_string(), Style::NORMAL.small().center());
    }
    doc.space(4);
}

/// "24.11.2026 · 14:30" and "Chek №123 · Zalda · Dilnoza", small, centred.
fn meta(doc: &mut Doc, order: &Order) {
    let when = order.paid_at.as_deref().or(order.created_at.as_deref()).and_then(time::parse).unwrap_or_else(time::now);
    doc.text(format!("{} · {}", time::dmy(when), time::hm(when)), Style::NORMAL.small().center());
    let word = if order.is_paid { tr("Chek", "Чек", "Receipt") } else { tr("Hisob", "Счёт", "Bill") };
    let mut facts = vec![format!("{word} №{}", order.number()), kind_label(order.order_type)];
    if let Some(name) = order.cashier.as_ref().and_then(|c| c.name.clone()).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        facts.push(name);
    }
    doc.text(facts.join(" · "), Style::NORMAL.small().center());
}

/// Who and where, large: the courier reads it at the door.
fn delivery(doc: &mut Doc, order: &Order) {
    doc.rule(Rule::Dashed);
    doc.text(tr("YETKAZIB BERISH", "ДОСТАВКА", "DELIVERY").to_string(), Style::NORMAL.small().heavy().center());
    if let Some(phone) = order_phone(order) {
        doc.text(tr("MIJOZ", "КЛИЕНТ", "CUSTOMER").to_string(), Style::NORMAL.small().bold());
        doc.text(pretty_phone(phone), Style::NORMAL.xlarge().heavy());
    }
    let (place, link) = split_address(order.delivery_address.as_deref().unwrap_or(""));
    if !place.is_empty() || link.is_some() {
        doc.text(tr("MANZIL", "АДРЕС", "ADDRESS").to_string(), Style::NORMAL.small().bold());
        let place = if place.is_empty() { tr("Xaritada belgilangan joy", "Точка на карте", "The point on the map").to_string() } else { place };
        doc.text(place, Style::NORMAL.large().bold());
    }
    // The point on the map as a QR: the courier's phone opens it in Maps.
    if let Some(link) = link {
        doc.space(6);
        doc.qr(link, 30);
        doc.text(tr("Xaritada ochish uchun skanerlang", "Сканируйте, чтобы открыть на карте", "Scan to open it on the map").to_string(), Style::NORMAL.small().center());
    }
}

/// A delivery address as the till stores it: the typed place, then
/// "GPS: lat, lng" and a Google Maps link once a point is picked on the map.
/// Returns the place (its lines joined) and the link, so people read the place
/// and the link becomes a QR instead of a long web address.
pub fn split_address(address: &str) -> (String, Option<String>) {
    let mut place = Vec::new();
    let mut link = None;
    for line in address.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("http://") || line.starts_with("https://") {
            link.get_or_insert_with(|| line.to_string());
        } else if !line.starts_with("GPS:") {
            place.push(line);
        }
    }
    (place.join(", "), link)
}

fn order_phone(order: &Order) -> Option<&str> {
    order.phone_number.as_deref().or(order.customer.as_ref().and_then(|c| c.phone.as_deref())).filter(|p| !p.is_empty())
}

/// One line per dish: the name, "2×" and the line's total; a note under it.
fn lines(doc: &mut Doc, items: &[OrderItem]) {
    for item in items {
        let total = item.price * item.quantity;
        let free = item.price.is_zero();
        doc.row(
            vec![
                Cell::fill(item.name()),
                Cell::fit(format!("{}×", item.quantity)),
                Cell::fit(if free { tr("Bepul", "Бесплатно", "Free").to_string() } else { total.display() }).right().bold(),
            ],
            Style::NORMAL,
        );
        if let Some(d) = item.detail.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            doc.text(d.trim_start_matches("Smart Coin ").to_string(), Style::NORMAL.small());
        }
    }
}

fn totals(doc: &mut Doc, order: &Order) {
    let subtotal: Money = order.items.iter().map(|i| i.price * i.quantity).sum();
    let discount = subtotal - order.total_amount;
    doc.rule(Rule::Dashed);
    if discount > Money::ZERO {
        doc.pair(tr("Oraliq summa", "Подытог", "Subtotal").to_string(), subtotal.display(), Style::NORMAL);
        let pct = order.discount_percent.filter(|p| !p.is_zero()).map(|p| format!(" {}%", p.display())).unwrap_or_default();
        doc.pair(format!("{}{pct}", tr("Chegirma", "Скидка", "Discount")), (-discount).display(), Style::NORMAL);
    }
    doc.row(
        vec![
            Cell::fill(tr("Jami", "Итого", "Total").to_string()),
            Cell::fit(crate::brand::with_currency(&order.total_amount.display())).right().heavy(),
        ],
        Style::NORMAL.xlarge().bold(),
    );
}

fn payments(doc: &mut Doc, order: &Order, ctx: &Context) {
    for p in &order.payments {
        doc.pair(method_label(&p.method, ctx.methods), p.amount.display(), Style::NORMAL);
    }
    if let Some(change) = ctx.change.filter(|c| *c > Money::ZERO) {
        doc.pair(tr("Qaytim", "Сдача", "Change").to_string(), change.display(), Style::NORMAL.bold());
    }
}

fn footer(doc: &mut Doc, order: &Order, ctx: &Context) {
    let d = ctx.design;
    let note = order.description.as_deref().map(str::trim).filter(|n| !n.is_empty() && !n.starts_with('⚡'));
    // A delivery shows its phone large at the top already.
    let phone = if order.order_type == OrderType::Delivery { None } else { order_phone(order) };
    if note.is_some() || phone.is_some() {
        doc.rule(Rule::Dashed);
        if let Some(note) = note {
            doc.text(tr("IZOH", "КОММЕНТАРИЙ", "NOTE").to_string(), Style::NORMAL.small().bold());
            doc.text(note.to_string(), Style::NORMAL);
        }
        if let Some(phone) = phone {
            doc.pair(tr("MIJOZ TEL", "ТЕЛ. КЛИЕНТА", "CUSTOMER PHONE").to_string(), pretty_phone(phone), Style::NORMAL.small());
        }
    }
    if ctx.member && d.coin_line && crate::brand::smart_coin() {
        doc.space(8);
        doc.text(
            tr("Smart Coin: tangalaringiz Telegram ilovada", "Smart Coin: ваши монеты — в Telegram", "Smart Coin: your coins are in the Telegram app")
                .to_string(),
            Style::NORMAL.small().bold().center(),
        );
    }
    if d.qr && !d.qr_data.trim().is_empty() {
        doc.space(10);
        doc.qr(d.qr_data.trim().to_string(), 36);
        if !d.qr_caption.trim().is_empty() {
            doc.text(d.qr_caption.trim().to_string(), Style::NORMAL.small().center());
        }
    }
    if d.big_number {
        doc.space(10);
        doc.text(tr("BUYURTMA RAQAMI", "НОМЕР ЗАКАЗА", "ORDER NUMBER").to_string(), Style::NORMAL.small().bold().center());
        doc.text(order.number(), Style::NORMAL.huge().heavy().center());
    }
    if !d.thanks.trim().is_empty() {
        doc.space(8);
        doc.text(d.thanks.trim().to_string(), Style::NORMAL.bold().center());
    }
    for line in d.footer.lines().map(str::trim).filter(|l| !l.is_empty()) {
        doc.text(line.to_string(), Style::NORMAL.small().center());
    }
}

fn method_label(code: &str, methods: &[PaymentMethod]) -> String {
    crate::brand::method_name(code, methods)
}

fn kind_label(t: OrderType) -> String {
    crate::i18n::order_type_label(t).to_string()
}

/// "998901234567" -> "+998 90 123 45 67" ("905321234567" -> "+90 532 123 45 67"
/// in Istanbul).
pub fn pretty_phone(phone: &str) -> String {
    crate::phone::pretty(phone)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_phone_numbers_never_crash() {
        // A Cyrillic "о" typed for a zero: 11 characters, 12 bytes.
        assert_eq!(pretty_phone("998901234о5"), "998901234о5");
        assert_eq!(pretty_phone("+998 90 123 45 67"), "+998 90 123 45 67");
        assert_eq!(pretty_phone("998901234567"), "+998 90 123 45 67");
        assert_eq!(pretty_phone(""), "");
    }

    fn ctx(design: &ReceiptDesign) -> Context<'_> {
        Context { design, methods: &[], logo: None, change: Some(Money::from_sum(4_000)), member: true }
    }

    #[test]
    fn a_receipt_renders_on_every_paper_width() {
        let design = ReceiptDesign { qr: true, qr_data: "https://t.me/example_bot".into(), ..Default::default() };
        let doc = receipt(&sample_order(), &ctx(&design));
        for dots in [384, 512, 576] {
            let bitmap =
                alpha_pos_print::render(&doc, &alpha_pos_print::RenderOptions { width_dots: dots, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 });
            assert_eq!(bitmap.width, dots);
            assert!(bitmap.height > 600, "{dots}: {}", bitmap.height);
        }
    }

    #[test]
    fn a_picked_map_point_prints_as_the_place_and_a_qr() {
        let stored = "Navbahor koʻchasi 7\nGPS: 40.70000, 72.30000\nhttps://maps.google.com/?q=40.70000,72.30000";
        assert_eq!(split_address(stored), ("Navbahor koʻchasi 7".to_string(), Some("https://maps.google.com/?q=40.70000,72.30000".to_string())));
        assert_eq!(split_address("GPS: 40.7, 72.3\nhttps://maps.google.com/?q=40.7,72.3").0, "");
        assert_eq!(split_address("Marhamat\n2-qavat"), ("Marhamat, 2-qavat".to_string(), None));
    }

    /// `ALPHA_POS_RECEIPT_PREVIEW=<folder>`: writes a paid receipt, a
    /// delivery bill and the shift's Z report, with the built-in logo, as the
    /// printer would print them (`ALPHA_POS_LANG=tr` for Turkish; run this
    /// test alone, the language is process-wide).
    #[test]
    fn previews_for_a_person_to_look_at() {
        let Some(dir) = std::env::var_os("ALPHA_POS_RECEIPT_PREVIEW") else { return };
        crate::brand::apply();
        if let Ok(lang) = std::env::var("ALPHA_POS_LANG") {
            crate::i18n::set_language(&lang);
        }
        let logo = Gray::from_png(crate::brand::receipt_logo()).unwrap();
        let design = ReceiptDesign::default();
        let change = if crate::brand::cents() { Money(250) } else { Money::from_sum(4_000) };
        let ctx = Context { design: &design, methods: &[], logo: Some(&logo), change: Some(change), member: crate::brand::smart_coin() };
        let paid = sample_order();
        let mut delivery = sample_order();
        delivery.order_type = OrderType::Delivery;
        delivery.is_paid = false;
        delivery.payments.clear();
        delivery.delivery_address =
            Some("Marhamat, Navbahor koʻchasi 7, 2-qavat\nGPS: 40.70000, 72.30000\nhttps://maps.google.com/?q=40.70000,72.30000".into());
        delivery.description = Some("Domofon 25, eshik oldida qoldiring".into());
        let telegram = telegram_order();
        // A shift's Z report: the cafe's money (kuruş in Istanbul), its methods.
        let tl = crate::brand::cents();
        let m = |som: i64, kurus: i64| if tl { Money(kurus) } else { Money::from_sum(som) };
        let shift = Shift {
            id: 12,
            user: Some(alpha_pos_core::model::Ref { id: Some(1), name: Some("Dilnoza".into()), phone: None }),
            start_time: paid.created_at.clone(),
            total_orders: Some(48),
            total_revenue: Some(m(4_312_000, 431_250)),
            cash_collected: Some(m(2_912_000, 291_250)),
            card_collected: Some(m(1_400_000, 140_000)),
            payme_collected: Some(Money::ZERO),
            expenses_total: Some(m(50_000, 5_000)),
            expected_cash: Some(m(2_862_000, 286_250)),
            avg_ticket: Some(m(89_833, 8_984)),
            items_sold: Some(131),
            cancelled_count: Some(1),
            cancelled_amount: Some(m(25_000, 2_500)),
            ..Default::default()
        };
        let card = if tl { crate::brand::CARD } else { "UZCARD" };
        let counted = [(CASH.to_string(), m(2_862_000, 286_200)), (card.to_string(), m(1_400_000, 140_000))];
        let breakdown = Breakdown {
            orders: 48,
            listed: m(4_312_000, 431_250),
            charged: m(4_312_000, 431_250),
            by_method: vec![(CASH.into(), m(2_912_000, 291_250)), (card.into(), m(1_400_000, 140_000))],
            by_type: vec![(OrderType::Pickup, 40, m(3_512_000, 351_250)), (OrderType::Hall, 8, m(800_000, 80_000))],
            top: paid.items.iter().map(|i| (i.name(), i.quantity * 12, i.price * i.quantity * 12)).collect(),
            ..Default::default()
        };
        let methods = crate::brand::payment_methods().unwrap_or_default();
        let z = shift_report(
            &ShiftReport {
                kind: ReportKind::Z,
                shift: &shift,
                expenses: &[],
                counted: &counted,
                expected_cash: shift.expected_cash,
                note: "",
                recounts: 0,
                breakdown: Some(&breakdown),
                printed_by: "Dilnoza",
            },
            &design,
            &methods,
        );
        let docs = [
            ("receipt-paid", receipt(&paid, &ctx)),
            ("receipt-delivery", receipt(&delivery, &ctx)),
            ("receipt-telegram", online_receipt(&telegram, &ctx)),
            ("kitchen-telegram", kitchen(&telegram, "", &|_| true, false).unwrap()),
            ("shift-z-report", z),
        ];
        for (name, doc) in docs {
            let bitmap =
                alpha_pos_print::render(&doc, &alpha_pos_print::RenderOptions { width_dots: 576, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 });
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.png")), bitmap.to_png()).unwrap();
        }
    }

    /// A Telegram delivery as the cloud sends it: the till's number 1, the
    /// customer's number at the start of the note.
    fn telegram_order() -> Order {
        let mut o = sample_order();
        o.order_origin = Origin::Telegram;
        o.order_type = OrderType::Delivery;
        o.status = OrderStatus::Open;
        o.display_id = Some(serde_json::json!(1));
        o.is_paid = false;
        o.payments.clear();
        o.description = Some("Telegram buyurtma #412 · To'lov: naqd · Eshik qo'ng'irog'i ishlamaydi · Aziza (@aziza)".into());
        o.delivery_address = Some("Marhamat, Navbahor koʻchasi 7, 2-qavat".into());
        o
    }

    #[test]
    fn a_telegram_order_prints_its_customers_number() {
        let design = ReceiptDesign::default();
        let order = telegram_order();
        let paper = format!("{:?}", online_receipt(&order, &ctx(&design)));
        assert!(paper.contains("№412") && paper.contains("\"412\""), "the receipt's number");
        assert!(!paper.contains("№1 "), "never the till's 1");
        assert!(paper.contains("Eshik qo'ng'irog'i ishlamaydi"), "the note is still there");
        let ticket = format!("{:?}", kitchen(&order, "", &|_| true, false).unwrap());
        assert!(ticket.contains("#412"), "the kitchen ticket's number");
    }

    #[test]
    fn the_built_in_logo_reads_and_no_coin_line_without_smart_coin() {
        let logo = Gray::from_png(crate::brand::receipt_logo()).expect("the kit's receipt logo is a PNG the printers read");
        assert_eq!(logo.width, 576);
        let design = ReceiptDesign::default();
        let doc = receipt(&sample_order(), &ctx(&design));
        let text = format!("{doc:?}");
        assert_eq!(text.contains("Smart Coin"), crate::brand::smart_coin());
    }

    #[test]
    fn kitchen_tickets_hold_only_their_station() {
        let order = sample_order();
        // The drinks: the cola, or Sultan Tandir's tea.
        let drinks = kitchen(&order, "Bar", &|i| i.name().contains("Cola") || i.name() == "Choy", false).unwrap();
        assert!(!drinks.is_empty());
        assert!(kitchen(&order, "Bar", &|_| false, false).is_none());
        assert!(kitchen(&order, "Bar", &|_| true, true).is_some(), "an added dish prints alone, marked as added");
    }
}
