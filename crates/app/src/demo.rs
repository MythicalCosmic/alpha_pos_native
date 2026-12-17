// Demo data and the built-in looks, until the live till connection lands.

use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

use crate::{AppWindow, CategoryData, Icons, LineData, MemberData, OrderState, ProductData, SegmentItem, Session};

pub use crate::theme::{Look, hex};

#[derive(Clone, Copy)]
pub enum State {
    Busy,
    Empty,
}

fn s(v: &str) -> SharedString {
    v.into()
}

pub fn sum(v: i64) -> String {
    // 125000 -> "125 000" with no-break spaces, the way prices are printed here.
    let digits = v.abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{00A0}');
        }
        out.push(ch);
    }
    if v < 0 { format!("−{out}") } else { out }
}

fn initials(name: &str) -> String {
    name.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect::<String>().to_uppercase()
}

pub fn fill(ui: &AppWindow, look: Look) {
    crate::theme::apply_look(ui, look);
    let icons = ui.global::<Icons>();
    let session = ui.global::<Session>();
    session.set_tenant(s(crate::brand::NAME));
    session.set_staff_name(s("Dilnoza Karimova"));
    session.set_staff_initials(s("DK"));
    session.set_staff_role(s("Kassir"));
    session.set_clock(s("12:45"));
    session.set_calls(2);
    session.set_open_orders(7);
    session.set_online(true);

    let cats: Vec<(i32, &str, Image, u32, i32)> = if shehir() {
        // Şehir Cafe's own menu.
        vec![
            (1, "Lavash", icons.get_sandwich(), 0xC9932B, 13),
            (2, "Non Kabob", icons.get_beef(), 0xB8742E, 4),
            (3, "Non Burger", icons.get_beef(), 0xE0782B, 7),
            (4, "Hot Dog", icons.get_flame(), 0xD2493A, 12),
            (5, "Burger va Durum", icons.get_beef(), 0xCF5E2E, 8),
            (6, "Sandwich", icons.get_sandwich(), 0x8A5A3C, 6),
            (7, "Pizza", icons.get_pizza(), 0xC0503A, 41),
            (8, "Chicken", icons.get_drumstick(), 0xB8742E, 33),
            (9, "Ichimliklar", icons.get_cup_soda(), 0x2F7FD0, 32),
            (10, "Muzqaymoq", icons.get_ice_cream_cone(), 0xC0508A, 6),
        ]
    } else {
        vec![
        (1, "Burgerlar", icons.get_beef(), 0xE0782B, 12),
        (2, "Lavash va shaurma", icons.get_sandwich(), 0xC9932B, 9),
        (3, "Hot-doglar", icons.get_flame(), 0xD2493A, 6),
        (4, "Pitsa", icons.get_pizza(), 0xCF5E2E, 8),
        (5, "Tovuq", icons.get_drumstick(), 0xB8742E, 7),
        (6, "Salatlar", icons.get_salad(), 0x3E9B5B, 5),
        (7, "Ichimliklar", icons.get_cup_soda(), 0x2F7FD0, 14),
        (8, "Kofe", icons.get_coffee(), 0x8A5A3C, 9),
        (9, "Desertlar", icons.get_cake_slice(), 0xC0508A, 6),
        (10, "Souslar", icons.get_soup(), 0x9A7A20, 8),
        ]
    };
    let categories: Vec<CategoryData> =
        cats.into_iter().map(|(id, name, icon, tone, count)| CategoryData { id, name: s(name), icon, tone: hex(tone), count }).collect();
    let state = ui.global::<OrderState>();
    state.set_categories(ModelRc::new(VecModel::from(categories)));
    state.set_category(1);

    state.set_order_types(ModelRc::new(VecModel::from(vec![
        SegmentItem { label: s("Zalda"), icon: icons.get_utensils() },
        SegmentItem { label: s("Olib ketish"), icon: icons.get_shopping_bag() },
        SegmentItem { label: s("Yetkazish"), icon: icons.get_bike() },
    ])));
    // Only a kit with Smart Coin shows its member slot.
    state.set_coins_available(crate::brand::LOYALTY);
}

/// The Şehir Cafe build shows Şehir's own menu.
fn shehir() -> bool {
    crate::brand::KIT == crate::brand::Kit::Shehir
}

pub fn state(ui: &AppWindow, which: State) {
    let state = ui.global::<OrderState>();
    let tone = |c: u32| hex(c);
    let icons = ui.global::<Icons>();
    let prod = |id: i32, name: &str, price: i64, t: u32, badge: &str, sold_out: bool, in_cart: i32, member: i64| ProductData {
        id,
        name: s(name),
        price: s(&sum(price)),
        photo: Image::default(),
        icon: crate::menu::icon_for(name, &icons),
        sizes: if name.contains("Mega") { 3 } else { 0 },
        tone: tone(t),
        badge: s(badge),
        sold_out,
        in_cart,
        member_price: if member > 0 { s(&sum(member)) } else { s("") },
        initials: s(&initials(name)),
    };
    let products = if shehir() {
        vec![
            prod(101, "Lavash Standart (Katta)", 36_000, 0xC9932B, "", false, 0, 0),
            prod(102, "Lavash Tandir", 38_000, 0xC9932B, "", false, 2, 0),
            prod(103, "Lavash Sirli", 38_000, 0xC9932B, "Yangi", false, 0, 0),
            prod(104, "Lavash Achchiq", 36_000, 0xD2493A, "", false, 0, 0),
            prod(105, "Lavash Halapino", 37_000, 0x6E7F3A, "", false, 1, 0),
            prod(106, "Lavash Big", 45_000, 0xC9932B, "", false, 0, 0),
            prod(107, "Tovuqlik lavash katta", 34_000, 0xB8742E, "", true, 0, 0),
            prod(108, "Donar", 48_000, 0x8A5A3C, "", false, 0, 0),
            prod(109, "Toster", 28_000, 0xCF5E2E, "", false, 0, 0),
            prod(110, "Lester", 22_000, 0xC0508A, "", false, 0, 0),
            prod(111, "Fri", 15_000, 0xE0A100, "", false, 0, 0),
            prod(112, "Fri katta", 28_000, 0xE0A100, "", false, 0, 0),
        ]
    } else {
        vec![
        prod(101, "Klassik burger", 32_000, 0xE0782B, "", false, 0, 0),
        prod(102, "Chizburger", 36_000, 0xE0782B, "", false, 2, 0),
        prod(103, "Dabl chizburger", 48_000, 0xE0782B, "Yangi", false, 0, 0),
        prod(104, "Smart burger", 52_000, 0xE0782B, "", false, 1, 46_000),
        prod(105, "Tovuq burger", 34_000, 0xB8742E, "", false, 0, 0),
        prod(106, "Baliq burger", 39_000, 0x2F7FD0, "", true, 0, 0),
        prod(107, "Achchiq burger", 37_000, 0xD2493A, "", false, 0, 0),
        prod(108, "BBQ burger", 44_000, 0x8A5A3C, "", false, 0, 0),
        prod(109, "Qo‘ziqorinli burger", 41_000, 0x6E7F3A, "", false, 0, 0),
        prod(110, "Bolalar burger", 24_000, 0xC0508A, "", false, 0, 0),
        prod(111, "Burger kombo", 59_000, 0xCF5E2E, "-10%", false, 0, 0),
        prod(112, "Mega burger", 64_000, 0x9A2E2E, "", false, 0, 0),
        ]
    };
    let busy = matches!(which, State::Busy);
    let line = |id: i32, name: &str, detail: &str, qty: i32, unit: i64, kind: &str| LineData {
        id,
        name: s(name),
        detail: s(detail),
        qty,
        unit_price: s(&sum(unit)),
        total: s(&if kind == "gift" { "0".to_string() } else { sum(unit * qty as i64) }),
        kind: s(kind),
        fresh: false,
    };
    let lines = if busy && shehir() {
        vec![
            line(1, "Lavash Tandir", "Piyozsiz", 2, 38_000, ""),
            line(2, "Lavash Halapino", "", 1, 37_000, ""),
            line(3, "Fri", "", 1, 15_000, ""),
            line(4, "Milliy Cola 0.5 L", "", 2, 8_000, ""),
            line(5, "Hot Dog Shehir", "Achchiq", 1, 22_000, ""),
        ]
    } else if busy {
        vec![
            line(1, "Chizburger", "Piyozsiz", 2, 36_000, ""),
            line(2, "Smart burger", "", 1, 46_000, ""),
            line(3, "Kartoshka fri, katta", "", 1, 18_000, ""),
            line(4, "Coca-Cola 0,5 l", "", 2, 9_000, ""),
            line(5, "Sous pishloqli", "Smart Coin sovg‘asi", 1, 4_000, "gift"),
        ]
    } else {
        vec![]
    };
    let products = products
        .into_iter()
        .map(|mut p| {
            if !busy {
                p.in_cart = 0;
                p.member_price = s("");
            }
            p
        })
        .collect::<Vec<_>>();
    state.set_products(ModelRc::new(VecModel::from(products)));
    state.set_lines(ModelRc::new(VecModel::from(lines)));
    state.set_selected_line(if busy { 2 } else { -1 });
    state.set_order_type(0);
    state.set_order_label(s("Buyurtma #128"));
    state.set_order_tag(s(""));
    state.set_photo_mode(false);
    state.set_member(if busy && crate::brand::LOYALTY {
        MemberData {
            attached: true,
            name: s("Aziz Rahimov"),
            phone: s("+998 90 123 45 67"),
            level: s("Oltin"),
            level_tone: hex(0xF0B429),
            balance: s("1 240"),
            earn: s("15"),
            gifts: 3,
            offline: false,
        }
    } else {
        MemberData::default()
    });
    if shehir() {
        state.set_subtotal(s(&sum(166_000)));
        state.set_discount(s(""));
        state.set_coins_earn(s(""));
        state.set_total(s(&if busy { sum(166_000) } else { "0".into() }));
    } else {
        state.set_subtotal(s(&sum(154_000)));
        state.set_discount(if busy { s(&sum(-6_000)) } else { s("") });
        state.set_coins_earn(if busy { s("15") } else { s("") });
        state.set_total(s(&if busy { sum(148_000) } else { "0".into() }));
    }
    state.set_can_pay(busy);
    if !busy {
        state.set_subtotal(s("0"));
    }
}

/// The sign-in screens with a few people (design review).
pub fn login(ui: &AppWindow, pin: bool) {
    use crate::{Login, Nav, Screen, StaffData};
    let session = ui.global::<Session>();
    session.set_date(s("Payshanba, 12-noyabr"));
    let login = ui.global::<Login>();
    let person = |id: i32, name: &str, role: &str, on: bool, t: u32| StaffData {
        id,
        name: s(name),
        initials: s(&initials(name)),
        role: s(role),
        on_shift: on,
        tone: hex(t),
    };
    login.set_staff(ModelRc::new(VecModel::from(vec![
        person(1, "Dilnoza Karimova", "Kassir", true, 0xC94C00),
        person(2, "Aziz Rahimov", "Menejer", false, 0x2F6BDB),
        person(3, "Sardor Tursunov", "Kassir", false, 0x1F9AA0),
        person(4, "Malika Yusupova", "Kassir", false, 0x7A5AC8),
        person(5, "Javohir Aliyev", "Oshpaz", false, 0x3E9B5B),
        person(6, "Nilufar Saidova", "Kassir", false, 0xC0508A),
    ])));
    login.set_server(s("192.168.1.20:8000"));
    login.set_server_state(s("ok"));
    login.set_version(s(&if shehir() { format!("v{}", env!("CARGO_PKG_VERSION")) } else { "Alpha POS 0.1.0".into() }));
    if pin {
        login.set_picked(1);
        login.set_picked_name(s("Dilnoza Karimova"));
        login.set_picked_initials(s("DK"));
        login.set_picked_role(s("Kassir"));
        login.set_picked_tone(hex(0xC94C00));
        login.set_pin_length(2);
        ui.global::<Nav>().set_screen(Screen::Pin);
    } else {
        ui.global::<Nav>().set_screen(Screen::Staff);
    }
}

/// The pay sheet: 0 one payment, 1 split evenly, 2 by dishes (design review).
pub fn payment(ui: &AppWindow, mode: i32) {
    use crate::{GuestRow, MethodData, PayLine, Payment};
    let icons = ui.global::<Icons>();
    let pay = ui.global::<Payment>();
    let tones = pay.get_guest_tones();
    let tone = |i: usize| slint::Model::row_data(&tones, i).unwrap_or_default();
    pay.set_methods(ModelRc::new(VecModel::from(vec![
        MethodData { code: s("CASH"), label: s("Naqd"), tone: hex(0x0E8655), icon: icons.get_banknote() },
        MethodData { code: s("UZCARD"), label: s("Uzcard"), tone: hex(0x2F6BDB), icon: icons.get_credit_card() },
        MethodData { code: s("HUMO"), label: s("Humo"), tone: hex(0x1F9AA0), icon: icons.get_credit_card() },
        MethodData { code: s("PAYME"), label: s("Payme"), tone: hex(0x00A8C6), icon: icons.get_smartphone() },
    ])));
    let units = |v: &[i32]| ModelRc::new(VecModel::from(v.to_vec()));
    let (a, b, c) = if shehir() { ("Lavash Sirli", "Milliy Cola 0.5 L", "Fri") } else { ("Chizburger", "Coca-Cola 0,5", "Kartoshka fri") };
    pay.set_lines(ModelRc::new(VecModel::from(vec![
        PayLine { key: 1, name: s(a), qty: 2, total: s(&sum(72_000)), units: units(if mode == 2 { &[0, 1] } else { &[] }) },
        PayLine { key: 2, name: s(b), qty: 2, total: s(&sum(18_000)), units: units(if mode == 2 { &[0, 1] } else { &[] }) },
        PayLine { key: 3, name: s(c), qty: 1, total: s(&sum(16_000)), units: units(if mode == 2 { &[0] } else { &[] }) },
    ])));
    pay.set_order_label(s("Buyurtma #128"));
    pay.set_items(5);
    pay.set_subtotal(s(&sum(106_000)));
    pay.set_total(s(&sum(106_000)));
    pay.set_discount(s(""));
    pay.set_percent(s(""));
    pay.set_discount_mode(s("open"));
    pay.set_can_discount(true);
    pay.set_percent_options(ModelRc::new(VecModel::from(vec![s("5"), s("10"), s("15"), s("20")])));
    pay.set_method(s("CASH"));
    pay.set_split_mode(mode);
    pay.set_done(false);
    pay.set_error(s(""));
    let guest = |i: usize, share: i64, method: &str, paid: bool, change: i64| GuestRow {
        label: s(&format!("{}-mehmon", i + 1)),
        share: s(&sum(share)),
        method: s(method),
        paid,
        empty: share == 0 && !paid,
        change: if change > 0 { s(&sum(change)) } else { s("") },
        tone: tone(i),
    };
    match mode {
        1 => {
            pay.set_guests(ModelRc::new(VecModel::from(vec![guest(0, 53_000, "Naqd", true, 47_000), guest(1, 53_000, "", false, 0)])));
            pay.set_guest(1);
            pay.set_method(s("UZCARD"));
            pay.set_entry(s(&sum(53_000)));
            pay.set_entry_fresh(true);
            pay.set_change(s(""));
            pay.set_quick(ModelRc::default());
        }
        2 => {
            pay.set_guests(ModelRc::new(VecModel::from(vec![guest(0, 61_000, "", false, 0), guest(1, 45_000, "", false, 0)])));
            pay.set_guest(0);
            pay.set_entry(s(&sum(100_000)));
            pay.set_entry_fresh(false);
            pay.set_change(s(&sum(39_000)));
            pay.set_quick(ModelRc::new(VecModel::from(vec![s(&sum(61_000)), s(&sum(65_000)), s(&sum(70_000)), s(&sum(100_000))])));
        }
        _ => {
            pay.set_guests(ModelRc::default());
            pay.set_entry(s(&sum(106_000)));
            pay.set_entry_fresh(true);
            pay.set_change(s(""));
            pay.set_quick(ModelRc::new(VecModel::from(vec![s(&sum(106_000)), s(&sum(110_000)), s(&sum(150_000)), s(&sum(200_000))])));
            pay.set_can_confirm(true);
        }
    }
    pay.set_all_paid(false);
    pay.set_open(true);
}

/// The member sheet with the gift shop: what can and cannot go on the order.
pub fn member_sheet(ui: &AppWindow) {
    use crate::{Member, PrizeRow};
    let m = ui.global::<Member>();
    let mut card = m.get_card();
    card.attached = true;
    card.name = "Dilnoza A.".into();
    card.phone = "+998 90 *** 45 67".into();
    card.level = "Kumush".into();
    card.balance = "240".into();
    card.offline = false;
    m.set_card(card);
    m.set_progress("Keyingi darajagacha yana 4 ta tashrif".into());
    let row = |id: i32, name: &str, cost: &str, rule: &str, reason: &str| PrizeRow {
        id,
        name: name.into(),
        cost: cost.into(),
        rule: rule.into(),
        enabled: reason.is_empty(),
        reason: reason.into(),
    };
    m.set_prizes(ModelRc::new(VecModel::from(vec![
        row(1, "Coca-Cola 0.5", "40", "", ""),
        row(2, "Kartoshka fri", "70", "50 000 soʻmdan katta buyurtmaga", ""),
        row(3, "Lavash", "120", "80 000 soʻmdan katta buyurtmaga", "Buyurtma 80 000 soʻmdan kam"),
        row(4, "Donar katta", "300", "Oltin+", "Yana 60 tanga kerak"),
    ])));
    m.set_prize_note("Buyurtma summasi: 62 000 soʻm".into());
    m.set_view(1);
    m.set_open(true);
}

/// The hall board with numbers in both halves (or the welcome, or a takeover).
pub fn board(w: &crate::CustomerWindow, standby: bool, takeover: &str) {
    use crate::Display;
    let d = w.global::<Display>();
    d.set_mode("queue".into());
    d.set_brand_upper(crate::brand::NAME.to_uppercase().into());
    d.set_date("25 Noyabr 2026".into());
    d.set_weekday("CHORSHANBA".into());
    d.set_hh("19".into());
    d.set_mm("42".into());
    d.set_ss("08".into());
    d.set_standby(standby);
    let list = |v: &[&str]| ModelRc::new(VecModel::from(v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>()));
    d.set_preparing(list(&["31", "32", "34", "35", "36", "38", "39", "105"]));
    d.set_ready(list(&["27", "28", "30"]));
    d.set_takeover(takeover.into());
}

/// The ✎ editor for one dish on a sent order.
pub fn note_editor(ui: &AppWindow) {
    let d = ui.global::<crate::Details>();
    d.set_draft(false);
    d.set_single(true);
    d.set_pick(1);
    d.set_pick_name("Lavash katta".into());
    d.set_line_note("Piyozsiz, Achchiq".into());
    d.set_quick_notes(ModelRc::new(VecModel::from(
        ["Piyozsiz", "Achchiq", "Achchiq emas", "Sousiz", "Mayonezsiz", "Pomidorsiz", "Ketchup bilan", "Muzsiz", "Alohida qadoqlang"]
            .iter()
            .map(|s| SharedString::from(*s))
            .collect::<Vec<_>>(),
    )));
    d.set_open(true);
}

/// The kitchen board: orders of every size in Smart POS's columns.
pub fn kitchen_board(ui: &AppWindow) {
    use crate::{KitchenColumn, KitchenItem, KitchenTicket, KitchenView};
    let item = |id: i32, name: &str, qty: i32, detail: &str, ready: bool| KitchenItem { id, name: name.into(), qty, detail: detail.into(), ready };
    let t = |id: i32, n: &str, items: Vec<KitchenItem>, note: &str, late: i32| KitchenTicket {
        id,
        number: n.into(),
        priority: false,
        age: "04:12".into(),
        late,
        progress: 0.2,
        items: ModelRc::new(VecModel::from(items)),
        note: note.into(),
        kind: 0,
        kind_label: "Zalda".into(),
        source: "Smena 1".into(),
        done: false,
        can_reopen: false,
    };
    let list = vec![
        t(1, "41", vec![item(1, "Lavash katta", 2, "Piyozsiz", false), item(2, "Hot dog", 1, "", true)], "", 0),
        t(2, "42", vec![item(3, "Burger", 1, "", false)], "", 1),
        t(
            3,
            "43",
            vec![
                item(4, "Lavash", 3, "Sousiz", false),
                item(5, "Donar", 2, "Achchiq", false),
                item(6, "Fri", 2, "", false),
                item(7, "Hot dog combo", 4, "", false),
                item(8, "Kartoshka", 1, "", false),
                item(9, "Shaurma", 2, "", false),
            ],
            "",
            2,
        ),
        t(4, "44", vec![item(10, "Pizza", 1, "", false), item(11, "Salat", 1, "", false), item(12, "Sok", 2, "", false)], "", 0),
        t(5, "45", vec![item(13, "Lavash", 1, "", false)], "Tez boʻlsin", 0),
        t(6, "46", vec![item(14, "Burger", 2, "", false), item(15, "Fri", 2, "", false)], "", 0),
        if shehir() {
            t(7, "47", vec![item(16, "Shehir Strips (5 ta)", 1, "", false), item(17, "Donar", 1, "", false)], "", 0)
        } else {
            t(7, "47", vec![item(16, "Smart strips 3ta BONUS", 1, "GIFT-U6FT3E", false), item(17, "Donar", 1, "", false)], "", 0)
        },
        t(8, "48", vec![item(18, "Lavash", 2, "", false), item(19, "Burger", 1, "Pomidorsiz", false), item(20, "Fri", 1, "", false)], "", 0),
    ];
    let k = ui.global::<KitchenView>();
    let n = 4usize;
    let mut cols: Vec<Vec<KitchenTicket>> = vec![Vec::new(); n];
    for (i, x) in list.iter().enumerate() {
        cols[i % n].push(x.clone());
    }
    k.set_tickets(ModelRc::new(VecModel::from(list)));
    k.set_columns(ModelRc::new(VecModel::from(cols.into_iter().map(|c| KitchenColumn { tickets: ModelRc::new(VecModel::from(c)) }).collect::<Vec<_>>())));
    k.set_problem("".into());
    k.set_tab(0);
    ui.global::<crate::Nav>().set_screen(crate::Screen::Kitchen);
}

/// A bill paid in parts: Uzcard 50 000, the rest in cash with change.
pub fn pay_parts(ui: &AppWindow) {
    use crate::{Payment, TenderData};
    let p = ui.global::<Payment>();
    p.set_split_mode(0);
    p.set_tenders(ModelRc::new(VecModel::from(vec![TenderData {
        label: "Uzcard".into(),
        amount: "50 000".into(),
        tone: slint::Color::from_rgb_u8(0x2F, 0x6B, 0xDB),
    }])));
    p.set_method("CASH".into());
    p.set_entry("200 000".into());
    p.set_entry_fresh(false);
    p.set_change("100 000".into());
    p.set_status("change".into());
    p.set_left("0".into());
}

/// The orders board as the till draws it (design review): a Telegram
/// delivery, picked, with orders cooking and one ready. `telegram_status`:
/// "OPEN" (waits for Accept) or "PREPARING" (sent straight to the kitchen).
/// The cloud's number is in the Telegram order's note ("Telegram buyurtma
/// #412 · …"); the till's own number for it is 1.
pub fn orders_board(ui: &AppWindow, telegram_status: &str) {
    use alpha_pos_core::model::{Order, OrderItem, OrderStatus, OrderType, Origin, PaymentLine};
    use alpha_pos_core::{Money, time};
    let ago = |minutes: i64| Some(format!("{}+05:00", time::stamp(time::now() - minutes * 60)));
    let item = |id: i64, name: &str, qty: i64, price: i64, detail: &str| OrderItem {
        id,
        product_name: Some(name.into()),
        quantity: qty,
        price: Money::from_sum(price),
        detail: (!detail.is_empty()).then(|| detail.to_string()),
        ..Default::default()
    };
    let order = |id: i64, number: i64, origin: Origin, kind: OrderType, status: OrderStatus, minutes: i64, items: Vec<OrderItem>| {
        let total: Money = items.iter().map(|i| i.price * i.quantity).sum();
        let paid = origin == Origin::Pos && status != OrderStatus::Open;
        Order {
            id,
            display_id: Some(serde_json::json!(number)),
            order_type: kind,
            order_origin: origin,
            status,
            is_paid: paid,
            total_amount: total,
            payments: if paid { vec![PaymentLine { method: "CASH".into(), amount: total }] } else { Vec::new() },
            items,
            created_at: ago(minutes),
            ..Default::default()
        }
    };
    let names: [&str; 9] = if shehir() {
        ["Lavash Tandir", "Fri", "Milliy Cola 0.5 L", "Non Burger Sirli", "Fri katta", "Pizza Peperoni (O'rta)", "Hot Dog Shehir", "Shehir Strips (5 ta)", "Moxito mango"]
    } else {
        ["Lavash tovuqli katta", "Fri", "Coca-Cola 0,5", "Chizburger", "Kartoshka fri katta", "Pitsa Peperoni", "Hot dog", "Strips 5 ta", "Mohito"]
    };
    let status = if telegram_status == "PREPARING" { OrderStatus::Preparing } else { OrderStatus::Open };
    let mut telegram = order(
        9214,
        1,
        Origin::Telegram,
        OrderType::Delivery,
        status,
        2,
        vec![item(1, names[0], 2, 38_000, "Piyozsiz"), item(2, names[1], 1, 15_000, ""), item(3, names[2], 2, 8_000, "")],
    );
    telegram.description = Some("Telegram buyurtma #412 · To'lov: naqd · Eshik qo'ng'irog'i ishlamaydi · Aziza (@aziza)".into());
    telegram.delivery_address = Some("Marhamat, Navbahor koʻchasi 7, 2-qavat\nGPS: 40.70000, 72.30000\nhttps://maps.google.com/?q=40.70000,72.30000".into());
    telegram.phone_number = Some("998901234567".into());
    let mut other = order(9211, 1, Origin::Telegram, OrderType::Pickup, OrderStatus::Preparing, 13, vec![item(4, names[5], 1, 73_000, "")]);
    other.description = Some("Telegram buyurtma #409 · To'lov: karta".into());
    other.phone_number = Some("998931231208".into());
    let orders = vec![
        telegram,
        order(9212, 212, Origin::Pos, OrderType::Hall, OrderStatus::Preparing, 10, vec![item(5, names[3], 1, 38_000, ""), item(6, names[4], 1, 28_000, "")]),
        other,
        order(9209, 209, Origin::Pos, OrderType::Pickup, OrderStatus::Preparing, 22, vec![item(7, names[6], 3, 22_000, "Achchiq")]),
        order(9207, 207, Origin::Pos, OrderType::Hall, OrderStatus::Ready, 28, vec![item(8, names[7], 1, 21_000, ""), item(9, names[8], 1, 15_000, "")]),
    ];
    crate::controller::demo_board(ui, &orders, 9214);
    ui.global::<Session>().set_open_orders(orders.len() as i32);
    ui.global::<crate::Nav>().set_screen(crate::Screen::Orders);
}

/// Settings → Appearance with this kit's looks (design review).
pub fn settings_looks(ui: &AppWindow, current: Look) {
    use crate::{LookData, Nav, Prefs, Screen};
    let p = ui.global::<Prefs>();
    let name = |l: Look| match (l, shehir()) {
        (Look::Day, _) => "Kunduzgi",
        (Look::Night, _) => "Tungi",
        (Look::Saffron, true) => "Yorugʻ",
        (Look::Saffron, false) => "Koʻmir",
        (Look::Auto, _) => "Avto",
    };
    let looks: Vec<LookData> = Look::ALL
        .iter()
        .map(|l| {
            let pal = crate::theme::resolve(*l, None, 12);
            LookData {
                key: s(l.name()),
                name: s(name(*l)),
                canvas: hex(pal.canvas),
                surface: hex(pal.surface),
                ink: hex(pal.ink),
                accent: hex(pal.accent),
                text: hex(pal.text),
            }
        })
        .collect();
    p.set_looks(ModelRc::new(VecModel::from(looks)));
    p.set_look(s(current.name()));
    let own = crate::theme::palette(current.at(12)).accent;
    p.set_accents(ModelRc::new(VecModel::from(std::iter::once(own).chain(crate::theme::ACCENTS).map(hex).collect::<Vec<_>>())));
    p.set_accent(-1);
    p.set_version(s(&format!("v{}", env!("CARGO_PKG_VERSION"))));
    p.set_can_manage(true);
    p.set_section(0);
    ui.global::<Nav>().set_screen(Screen::Settings);
}

/// The customer's screen in mirror mode: "idle", "order" or "paid" (design
/// review). `qr`: the receipt's QR offered on it.
pub fn mirror(w: &crate::CustomerWindow, state: &str, qr: bool) {
    use crate::{Display, DisplayLine};
    let d = w.global::<Display>();
    d.set_mode("mirror".into());
    d.set_brand(crate::brand::NAME.into());
    d.set_clock("12:45".into());
    d.set_state(state.into());
    let line = |name: &str, qty: i32, unit: i64| DisplayLine { name: s(name), qty, total: s(&sum(unit * qty as i64)) };
    let lines = if shehir() {
        vec![line("Lavash Tandir", 2, 38_000), line("Lavash Halapino", 1, 37_000), line("Fri", 1, 15_000), line("Milliy Cola 0.5 L", 2, 8_000)]
    } else {
        vec![line("Chizburger", 2, 36_000), line("Kartoshka fri, katta", 1, 18_000), line("Coca-Cola 0,5 l", 2, 9_000)]
    };
    d.set_lines(ModelRc::new(VecModel::from(lines)));
    d.set_discount("".into());
    d.set_total(s(&sum(if shehir() { 144_000 } else { 108_000 })));
    d.set_items("6 ta".into());
    d.set_member(false);
    d.set_paid_number("128".into());
    d.set_paid_change(s(&sum(6_000)));
    if qr {
        d.set_join_qr(crate::controller::demo_qr("https://t.me/example_bot"));
        d.set_join_text(if crate::brand::LOYALTY {
            "Telefoningizni ayting yoki QR ni skanerlang — har xariddan tanga yigʻing".into()
        } else {
            "Telegram orqali yetkazib berish".into()
        });
    } else {
        d.set_join_text("".into());
    }
}

/// The licence gate over the till (design review).
pub fn licence_gate(ui: &AppWindow, on: bool) {
    let l = ui.global::<crate::Licence>();
    l.set_message(if on { "Litsenziya muddati tugagan. Administrator bilan bogʻlaning.".into() } else { "".into() });
    l.set_blocked(on);
}
