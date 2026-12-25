//! Smart Coin at the till: members found by QR code or phone (scanned on any
//! screen or typed on the member sheet), their card, level perks, gift codes,
//! and the USB scanner itself.

use crate::errors::Say;
use std::rc::Rc;
use std::time::Instant;

use alpha_pos_core::Money;
use alpha_pos_core::model::{MemberLookup, Product};
use alpha_pos_core::scan::{KeyVerdict, Scan, classify};
use alpha_pos_core::ticket::LineKind;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{App, mask_phone};
use crate::i18n::tr;
use crate::theme::hex;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Member, MemberData, OrderState, PerkChip, PrizeRow, Scanner};

const MEMBER_PRICE: &str = "member_price";
const FREE_SAUCE: &str = "free_sauce";
const DRINK_UPSIZE: &str = "drink_upsize";

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let order = ui.global::<OrderState>();
    on!(app, order, on_member_detach, |app| app.detach_member());
    on!(app, order, on_member_open, |app| app.open_member_sheet());
    on!(app, order, on_member_type_code, |app| app.open_member_sheet());

    let m = ui.global::<Member>();
    on!(app, m, on_key, |app, k| app.member_key(&k));
    on!(app, m, on_find, |app| app.member_find());
    on!(app, m, on_add_special, |app| app.add_special());
    on!(app, m, on_add_sauce, |app, id| app.add_perk(FREE_SAUCE, id as i64));
    on!(app, m, on_add_drink, |app, id| app.add_perk(DRINK_UPSIZE, id as i64));
    on!(app, m, on_buy_prize, |app, id| app.buy_prize(id as i64));
    on!(app, m, on_detach, |app| {
        app.detach_member();
        app.ui().global::<Member>().set_open(false);
    });
    on!(app, m, on_close, |app| app.ui().global::<Member>().set_open(false));
    on!(app, m, on_search_again, |app| app.member_find_view());

    let scanner = ui.global::<Scanner>();
    let weak = Rc::downgrade(app);
    scanner.on_key(move |text| weak.upgrade().is_some_and(|app| app.key(&text)));
}

impl App {
    // --- the sheet ------------------------------------------------------------

    fn open_member_sheet(&self) {
        if !crate::brand::smart_coin() {
            return;
        }
        if self.s.borrow().member.is_some() {
            self.render_member_sheet();
            let ui = self.ui();
            let m = ui.global::<Member>();
            m.set_error("".into());
            m.set_view(1);
            m.set_open(true);
        } else {
            self.member_find_view();
            self.ui().global::<Member>().set_open(true);
        }
    }

    fn member_find_view(&self) {
        self.s.borrow_mut().member_entry.clear();
        let ui = self.ui();
        let m = ui.global::<Member>();
        m.set_entry("".into());
        m.set_entry_kind("".into());
        m.set_error("".into());
        m.set_busy(false);
        m.set_view(0);
    }

    fn member_key(&self, k: &str) {
        let entry = {
            let mut s = self.s.borrow_mut();
            match k {
                "back" => {
                    s.member_entry.pop();
                }
                "000" => s.member_entry.push_str("000"),
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => s.member_entry.push_str(d),
                _ => {}
            }
            s.member_entry.truncate(12);
            s.member_entry.clone()
        };
        let ui = self.ui();
        let m = ui.global::<Member>();
        m.set_error("".into());
        m.set_entry(pretty_entry(&entry).into());
        m.set_entry_kind(entry_kind(&entry).into());
    }

    fn member_find(self: &Rc<Self>) {
        let entry = self.s.borrow().member_entry.clone();
        let value = if entry_kind(&entry) == "code" { format!("SC{entry}") } else { entry };
        match classify(&value) {
            Scan::Member(code) => self.find_member(code, true),
            Scan::Phone(phone) => self.find_member(phone, false),
            Scan::BadMemberCode(_) => self.ui().global::<Member>().set_error(tr(
                "Kod notoʻgʻri — raqamlarni qayta tekshiring",
                "Код неверный — проверьте цифры",
                "That code is not valid: check the digits",
            )),
            _ => self.ui().global::<Member>().set_error(tr(
                "Telefon yoki kodni toʻliq kiriting",
                "Введите телефон или код полностью",
                "Type the whole phone or code",
            )),
        }
    }

    pub(super) fn render_member_sheet(&self) {
        let ui = self.ui();
        let m = ui.global::<Member>();
        let s = self.s.borrow();
        let Some(member) = s.member.as_ref() else {
            return;
        };
        m.set_card(member_card(Some(member)));
        let coins = member.coins.as_ref().filter(|c| c.found);
        m.set_progress(
            coins
                .and_then(|c| c.next_level_visits_needed)
                .filter(|n| *n > 0)
                .map(|n| match crate::i18n::language().as_str() {
                    "ru" => format!("До следующего уровня: {n} визит(а)"),
                    "en" => format!("{n} more visits to the next level"),
                    "tr" => format!("Bir sonraki seviyeye {n} ziyaret kaldı"),
                    _ => format!("Keyingi darajagacha yana {n} ta tashrif"),
                })
                .unwrap_or_default()
                .into(),
        );
        let multiplier = coins.and_then(|c| c.today_multiplier.as_ref()).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|t| t.parse().ok())));
        let mut today = Vec::new();
        if let Some(name) = coins.and_then(|c| c.today_special_name.clone()).filter(|n| !n.trim().is_empty()) {
            today.push(format!("{}: {name}", tr("Bugun", "Сегодня", "Today")));
        }
        if let Some(x) = multiplier.filter(|x| *x > 1.0) {
            today.push(format!("×{} {}", trim_float(x), tr("tanga", "монет", "coins")));
        }
        if member.coins.as_ref().is_some_and(|c| !c.found) {
            today.push(
                tr(
                    "Yangi aʼzo: bu raqamga tangalar shu buyurtmadan boshlab yoziladi",
                    "Новый участник: монеты начнут копиться на этот номер с этого заказа",
                    "New member: coins start building on this number from this order",
                )
                .to_string(),
            );
        }
        m.set_today(today.join(" · ").into());

        let perks = coins.and_then(|c| c.perks.as_ref());
        let menu = s.menu.as_ref();
        let paid = s.ticket.paid;
        let used = |perk: &str| s.ticket.lines.iter().filter(|l| matches!(&l.kind, LineKind::Perk { perk: p } if perk_key(p) == perk)).count() as i64;
        let limit = |per_order: i64| if per_order > 0 { per_order } else { 1 };

        // The member price of the day.
        let special = perks.and_then(|p| p.member_price.as_ref()).and_then(|mp| Some((mp, menu?.product(mp.product_id?)?)));
        m.set_has_special(special.is_some());
        if let Some((mp, product)) = special {
            m.set_special_name(product.name.clone().into());
            m.set_special_price(mp.member_price.display().into());
            m.set_special_was(format!("{} {}", product.price.display(), tr("oʻrniga", "вместо", "instead of")).into());
            m.set_special_enabled(!paid && used(MEMBER_PRICE) < limit(mp.per_order));
        }

        // Free sauce and drink upsize: the products the perk allows.
        let subtotal: Money = s.ticket.lines.iter().filter(|l| matches!(l.kind, LineKind::Normal)).map(|l| l.total()).sum();
        let chips = |ids: &[i64], categories: &[i64], open: bool| -> Vec<PerkChip> {
            let Some(menu) = menu else { return Vec::new() };
            let mut products: Vec<&Product> = ids.iter().filter_map(|id| menu.product(*id)).collect();
            for c in categories {
                products.extend(menu.in_category(*c).into_iter().filter(|p| !ids.contains(&p.id)));
            }
            products.truncate(12);
            products.into_iter().map(|p| PerkChip { id: p.id as i32, label: p.name.clone().into(), note: SharedString::new(), enabled: open }).collect()
        };
        if let Some(sauce) = perks.and_then(|p| p.free_sauce.as_ref()) {
            let min_ok = sauce.min_subtotal.is_none_or(|min| subtotal >= min);
            let open = !paid && min_ok && used(FREE_SAUCE) < limit(sauce.per_order);
            m.set_sauces(ModelRc::new(VecModel::from(chips(&sauce.product_ids, &sauce.category_ids, open))));
            let mut note = format!("{} {} {}", tr("buyurtmaga", "на заказ", "per order:"), limit(sauce.per_order), tr("ta", "шт", ""));
            if let Some(min) = sauce.min_subtotal.filter(|_| !min_ok) {
                note = format!("{} {}", tr("buyurtma summasi kamida", "сумма заказа от", "orders from"), min.display());
            }
            m.set_sauce_note(note.trim().to_string().into());
        } else {
            m.set_sauces(ModelRc::default());
        }
        if let Some(drink) = perks.and_then(|p| p.drink_upsize.as_ref()) {
            let open = !paid && used(DRINK_UPSIZE) < limit(drink.per_order);
            m.set_drinks(ModelRc::new(VecModel::from(chips(&drink.product_ids, &drink.category_ids, open))));
            m.set_drink_note(tr("bir oʻlcham kattasi beriladi", "выдать на размер больше", "hand over the next size up"));
        } else {
            m.set_drinks(ModelRc::default());
        }
        let club: Vec<String> = coins
            .map(|c| c.subscriptions.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|sub| {
                let mut line = sub.plan_name.clone();
                if sub.today_left > 0 {
                    line.push_str(&format!(" · {} {} {}", tr("bugun", "сегодня", "today"), sub.today_left, tr("ta qoldi", "осталось", "left")));
                }
                if let Some(end) = sub.ends_on.as_deref() {
                    line.push_str(&format!(" · {end} {}", tr("gacha", "до", "until")));
                }
                line
            })
            .collect();
        m.set_club(club.join("\n").into());
        let rewards = coins.map(|c| c.rewards.as_slice()).unwrap_or_default();
        let order_sum = subtotal.tiyin() / 100;
        let lang = crate::i18n::language();
        let rows: Vec<PrizeRow> = rewards
            .iter()
            .map(|r| {
                let on_ticket = s.ticket.lines.iter().any(|l| matches!(&l.kind, LineKind::Gift { code } if is_buy_of(code, r.id)));
                let reason = prize_blocker(r, order_sum, paid, on_ticket);
                PrizeRow {
                    id: r.id as i32,
                    name: r.name_in(&lang).into(),
                    cost: som(r.points_cost).into(),
                    rule: prize_rule(r).into(),
                    enabled: reason.is_none(),
                    reason: reason.unwrap_or_default().into(),
                }
            })
            .collect();
        m.set_prizes(ModelRc::new(VecModel::from(rows)));
        m.set_prize_note(if rewards.is_empty() {
            SharedString::new()
        } else {
            format!("{}: {} {}", tr("Buyurtma summasi", "Сумма заказа", "Order sum"), som(order_sum), tr("soʻm", "сум", "so'm")).into()
        });
    }

    /// The cashier tapped a gift on the member's card: it is bought with the
    /// member's coins and goes on this order as its 0-price line. The cloud
    /// checks the coins and the minimum order again.
    fn buy_prize(self: &Rc<Self>, id: i64) {
        let picked = {
            let s = self.s.borrow();
            let Some(member) = s.member.as_ref() else { return };
            let Some(reward) = member.coins.as_ref().and_then(|c| c.rewards.iter().find(|r| r.id == id)).cloned() else { return };
            let order_sum = s.ticket.lines.iter().filter(|l| matches!(l.kind, LineKind::Normal)).map(|l| l.total()).sum::<Money>().tiyin() / 100;
            let on_ticket = s.ticket.lines.iter().any(|l| matches!(&l.kind, LineKind::Gift { code } if is_buy_of(code, id)));
            if let Some(why) = prize_blocker(&reward, order_sum, s.ticket.paid, on_ticket) {
                drop(s);
                self.ui().global::<Member>().set_error(why.into());
                return;
            }
            (reward, member.phone.clone(), order_sum)
        };
        let (reward, phone, order_sum) = picked;
        let nonce: String = alpha_pos_api::new_key().chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_uppercase();
        let code = buy_code(id, &phone, order_sum, &nonce);
        self.s.borrow_mut().gift_minimums.insert(code.clone(), reward.min_order_uzs);
        let name = reward.name_in(&crate::i18n::language());
        self.ui().global::<Member>().set_error(SharedString::new());
        self.add_gift_named(code, Some(name));
        self.render_member_sheet();
    }

    /// The member's card again from the cloud (after coins were spent), without a toast.
    fn refresh_member_quietly(self: &Rc<Self>) {
        let Some(phone) = self.s.borrow().member.as_ref().map(|m| m.phone.clone()) else { return };
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.member_by_phone(&phone),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let Ok(fresh) = res else { return };
                {
                    let mut s = app.s.borrow_mut();
                    match s.member.as_ref() {
                        Some(m) if m.phone == fresh.phone => s.member = Some(fresh),
                        _ => return,
                    }
                }
                app.render_member_sheet();
                app.render_ticket();
            },
        );
    }

    /// Pay is held while a gift sits on an order smaller than its rule allows
    /// (a dish was taken off after the gift went on).
    pub(super) fn gift_rule_broken(&self) -> Option<String> {
        let s = self.s.borrow();
        let order_sum = s.ticket.lines.iter().filter(|l| matches!(l.kind, LineKind::Normal)).map(|l| l.total()).sum::<Money>().tiyin() / 100;
        let need = s
            .ticket
            .lines
            .iter()
            .filter_map(|l| match &l.kind {
                LineKind::Gift { code } => s.gift_minimums.get(code).copied(),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        (need > order_sum).then(|| {
            format!(
                "{} {} {}",
                tr("Sovgʻa uchun buyurtma kamida", "Для подарка заказ должен быть от", "The gift needs an order of at least"),
                som(need),
                tr("soʻm boʻlishi kerak", "сум", "so'm"),
            )
        })
    }

    fn add_special(self: &Rc<Self>) {
        let product = {
            let s = self.s.borrow();
            s.member.as_ref().and_then(|m| m.coins.as_ref()).and_then(|c| c.perks.as_ref()).and_then(|p| p.member_price.as_ref()).and_then(|mp| mp.product_id)
        };
        if let Some(product) = product {
            self.add_perk(MEMBER_PRICE, product);
        }
    }

    /// One unit of a level perk: on a draft it waits for the order to be
    /// created; on an order already on the till it is added at once.
    fn add_perk(self: &Rc<Self>, perk: &'static str, product_id: i64) {
        let (order, line) = {
            let s = self.s.borrow();
            let Some(product) = s.menu.as_ref().and_then(|m| m.product(product_id)).cloned() else {
                return;
            };
            let member = s.member.as_ref();
            let unit = match perk {
                MEMBER_PRICE => member
                    .and_then(|m| m.coins.as_ref())
                    .and_then(|c| c.perks.as_ref())
                    .and_then(|p| p.member_price.as_ref())
                    .map_or(product.price, |mp| mp.member_price),
                FREE_SAUCE => Money::ZERO,
                _ => product.price,
            };
            (s.ticket.order_id, (product, unit))
        };
        let (product, unit) = line;
        let ui = self.ui();
        ui.global::<Member>().set_error("".into());
        match order {
            Some(order_id) => {
                self.edit_on_till(move |till| till.add_perk(order_id, perk, product_id).map(|_| ()), order_id);
                self.toast(&format!("{} · {}", perk_label(perk), product.name), "good");
            }
            None => {
                let label = format!("{} · {}", product.name, perk_label(perk));
                let mut s = self.s.borrow_mut();
                let key = s.ticket.add_smart_coin(LineKind::Perk { perk: perk.to_string() }, product_id, &label, unit);
                s.fresh = Some(key);
            }
        }
        self.render_ticket();
        self.render_products();
        self.render_member_sheet();
    }

    // --- members --------------------------------------------------------------

    pub(super) fn detach_member(self: &Rc<Self>) {
        let (order, has_perks) = {
            let s = self.s.borrow();
            let perks = s.ticket.lines.iter().any(|l| matches!(l.kind, LineKind::Perk { .. }));
            (s.ticket.order_id, perks)
        };
        // Perks belong to the member: the till refuses to take the phone off
        // while they are on the order.
        if order.is_some() && has_perks {
            self.toast(&tr("Avval imtiyoz qatorlarini oʻchiring", "Сначала удалите строки привилегий", "Remove the perk lines first"), "bad");
            return;
        }
        {
            let mut s = self.s.borrow_mut();
            s.member = None;
            s.ticket.phone = None;
        }
        self.clear_history();
        // An order on the till loses the phone there too, so the coins do
        // not go to that member after all.
        if let Some(order_id) = order {
            self.edit_on_till(move |till| till.set_phone(order_id, ""), order_id);
        }
        self.render_ticket();
        self.render_products();
    }

    fn on_scan(self: &Rc<Self>, raw: &str) {
        if !crate::brand::smart_coin() {
            // No Smart Coin here: a scanned code is nothing this till knows.
            let text = raw.trim();
            if !text.is_empty() {
                self.toast(&format!("{}: {text}", tr("Nomaʼlum kod", "Неизвестный код", "Unknown code")), "bad");
            }
            return;
        }
        match classify(raw) {
            Scan::Member(code) => self.find_member(code, true),
            Scan::Phone(phone) => self.find_member(phone, false),
            Scan::BadMemberCode(_) => self.toast(
                &tr("Kod notoʻgʻri oʻqildi — qayta skanerlang", "Код считан неверно — сканируйте ещё раз", "The code did not read right — scan again"),
                "bad",
            ),
            Scan::Gift(code) => self.add_gift(code),
            Scan::Unknown(text) => self.toast(&format!("{}: {text}", tr("Nomaʼlum kod", "Неизвестный код", "Unknown code")), "bad"),
        }
    }

    pub(super) fn find_member(self: &Rc<Self>, value: String, is_code: bool) {
        if self.s.borrow().user.is_none() || !crate::brand::smart_coin() {
            return;
        }
        if self.s.borrow().coins_off {
            if is_code {
                self.coins_unavailable();
            }
            return;
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        let ui = self.ui();
        // The member goes on the ticket that was on screen when they were
        // scanned, never on the next customer's.
        let serial = self.s.borrow().ticket.serial;
        ui.global::<OrderState>().set_scanner_ready(false);
        ui.global::<Member>().set_busy(true);
        spawn(
            Lane::Side,
            move || {
                if is_code { till.member_by_code(&value) } else { till.member_by_phone(&value) }
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                ui.global::<OrderState>().set_scanner_ready(true);
                let m = ui.global::<Member>();
                m.set_busy(false);
                if !app.same_ticket(serial) {
                    log::info!("a member lookup answered after the ticket changed: not attached");
                    return;
                }
                match res {
                    Ok(member) => {
                        app.attach_member(member);
                        if m.get_open() {
                            app.render_member_sheet();
                            m.set_view(1);
                        }
                    }
                    Err(e) if e.is_missing_route() => {
                        app.no_coins_on_till();
                        if is_code || m.get_open() {
                            app.coins_unavailable();
                        }
                        m.set_open(false);
                    }
                    Err(e) if m.get_open() => m.set_error(e.say().into()),
                    Err(e) => app.fail(&e),
                }
            },
        );
    }

    /// The till server has no Smart Coin (an older version): the slot goes
    /// and no lookups are made, instead of an error each time.
    pub(super) fn no_coins_on_till(&self) {
        if !self.s.borrow().coins_off {
            log::warn!("this till server has no Smart Coin (/coins/member is missing): Smart Coin is off on this till");
        }
        self.s.borrow_mut().coins_off = true;
        self.ui().global::<OrderState>().set_coins_available(false);
    }

    fn coins_unavailable(&self) {
        if !crate::brand::smart_coin() {
            return;
        }
        self.toast(
            &tr(
                "Smart Coin bu kassa serverida hali yoʻq — serverni yangilash kerak",
                "Smart Coin на этом сервере кассы пока нет — нужно обновить сервер",
                "Smart Coin is not on this till server yet: it needs an update",
            ),
            "bad",
        );
    }

    pub(super) fn attach_member(self: &Rc<Self>, member: MemberLookup) {
        let phone = member.phone.clone();
        let order = {
            let mut s = self.s.borrow_mut();
            s.ticket.phone = Some(phone.clone());
            s.member = Some(member.clone());
            s.ticket.order_id
        };
        let hello = match member.coins.as_ref() {
            Some(c) if c.found => format!("{} · {} {}", c.name.clone().unwrap_or_else(|| mask_phone(&phone)), c.balance, tr("tanga", "монет", "coins")),
            Some(_) => {
                tr("Yangi mijoz — tangalar shu buyurtmadan", "Новый клиент — монеты с этого заказа", "New member — coins start with this order").to_string()
            }
            None => {
                tr("Internet yoʻq — tangalar keyin qoʻshiladi", "Нет интернета — монеты добавятся позже", "No internet — coins are added later").to_string()
            }
        };
        self.toast(&hello, "good");
        self.load_history(&phone);
        if let Some(order_id) = order {
            self.edit_on_till(move |till| till.set_phone(order_id, &phone), order_id);
        }
        self.render_ticket();
        self.render_products();
    }

    fn add_gift(self: &Rc<Self>, code: String) {
        self.add_gift_named(code, None);
    }

    /// `name`: what the ticket shows until the till answers (a bought gift's name).
    fn add_gift_named(self: &Rc<Self>, code: String, name: Option<String>) {
        if self.s.borrow().user.is_none() || !crate::brand::smart_coin() {
            return;
        }
        let bought = name.is_some();
        let order = self.s.borrow().ticket.order_id;
        match order {
            Some(order_id) => {
                let till = self.till();
                let weak = Rc::downgrade(self);
                let serial = self.s.borrow().ticket.serial;
                spawn(
                    Lane::Order,
                    move || {
                        let added = till.add_gift(order_id, &code)?;
                        till.order(order_id).map(|order| (added, order, code))
                    },
                    move |res| {
                        let Some(app) = weak.upgrade() else { return };
                        if let Ok((added, _, code)) = &res
                            && let Some(min) = added.gift.as_ref().and_then(|g| g.get("min_order_uzs")).and_then(|v| v.as_i64())
                        {
                            app.s.borrow_mut().gift_minimums.insert(code.clone(), min);
                        }
                        match res {
                            Ok(_) if !app.same_ticket(serial) => {
                                app.toast(&tr("Sovgʻa qoʻshildi", "Подарок добавлен", "Gift added"), "good");
                            }
                            Ok((_, order, _)) => {
                                app.s.borrow_mut().ticket.sync_from(&order);
                                app.toast(&tr("Sovgʻa qoʻshildi", "Подарок добавлен", "Gift added"), "good");
                                app.render_ticket();
                                if bought {
                                    app.refresh_member_quietly();
                                }
                            }
                            Err(e) if e.is_missing_route() => {
                                app.no_coins_on_till();
                                app.coins_unavailable();
                            }
                            Err(e) => app.fail(&e),
                        }
                    },
                );
            }
            None => {
                // A draft: the gift is claimed when the order is created.
                let added = {
                    let mut s = self.s.borrow_mut();
                    if s.pending_gift_codes.contains(&code) {
                        false
                    } else {
                        s.pending_gift_codes.push(code.clone());
                        let label = match &name {
                            Some(name) => format!("{} · {name}", tr("Sovgʻa", "Подарок", "Gift")),
                            None => format!("{} {code}", tr("Sovgʻa", "Подарок", "Gift")),
                        };
                        let key = s.ticket.add_smart_coin(LineKind::Gift { code: code.clone() }, 0, &label, Money::ZERO);
                        s.fresh = Some(key);
                        true
                    }
                };
                if added {
                    self.toast(
                        &tr("Sovgʻa buyurtma yuborilganda qoʻshiladi", "Подарок добавится при отправке заказа", "The gift is claimed when the order is sent"),
                        "good",
                    );
                }
                self.render_ticket();
            }
        }
    }

    // --- the scanner ----------------------------------------------------------

    /// Every key on every screen passes here first. Returns true to swallow it.
    fn key(self: &Rc<Self>, text: &str) -> bool {
        let verdict = {
            let mut s = self.s.borrow_mut();
            if s.burst.pending().is_empty() && text != "\n" && text != "\r" {
                s.search_before_burst = Some(self.ui().global::<OrderState>().get_search().to_string());
            }
            s.burst.key(text, Instant::now())
        };
        match verdict {
            KeyVerdict::Pass => false,
            KeyVerdict::Scan(code) => {
                // Undo what the burst typed into a focused search field. (The
                // state is let go first: `search` borrows it again.)
                let before = self.s.borrow_mut().search_before_burst.take();
                if let Some(before) = before {
                    let ui = self.ui();
                    let order = ui.global::<OrderState>();
                    if order.get_search().as_str() != before {
                        order.set_search(before.clone().into());
                        self.search(&before);
                    }
                }
                if self.s.borrow().user.is_some() {
                    self.on_scan(&code);
                }
                true
            }
        }
    }
}

/// The till's purchase code for a gift picked on the card (the cloud reads it back).
fn buy_code(reward: i64, phone: &str, order_sum: i64, nonce: &str) -> String {
    format!("GIFT-BUY-{reward}-{phone}-{}-{nonce}", order_sum.max(0))
}

fn is_buy_of(code: &str, reward: i64) -> bool {
    code.starts_with(&format!("GIFT-BUY-{reward}-"))
}

/// "50 000".
fn som(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// "50 000 soʻmdan buyurtmaga · Oltin+" under the gift's name.
fn prize_rule(r: &alpha_pos_core::model::TillReward) -> String {
    let mut parts = Vec::new();
    if r.min_order_uzs > 0 {
        parts.push(match crate::i18n::language().as_str() {
            "ru" => format!("к заказу от {} сум", som(r.min_order_uzs)),
            "en" => format!("with orders from {} so'm", som(r.min_order_uzs)),
            "tr" => format!("{} so'm üzeri siparişlerde", som(r.min_order_uzs)),
            _ => format!("{} soʻmdan katta buyurtmaga", som(r.min_order_uzs)),
        });
    }
    if let Some(level) = r.min_level.as_deref().filter(|l| !l.is_empty()) {
        parts.push(format!("{level}+"));
    }
    parts.join(" · ")
}

/// Why the gift cannot go on this order now, or None when it can.
fn prize_blocker(r: &alpha_pos_core::model::TillReward, order_sum: i64, paid: bool, on_ticket: bool) -> Option<String> {
    let why = if paid {
        tr("Buyurtma toʻlangan", "Заказ оплачен", "The order is paid")
    } else if on_ticket {
        tr("Shu buyurtmada bor", "Уже в этом заказе", "Already on this order")
    } else if !r.claimed {
        tr("Mijoz Telegramda Smart Coin'ni ulamagan", "Клиент не подключил Smart Coin в Telegram", "Not linked in Telegram yet")
    } else if !r.for_till {
        tr("Kassada berilmaydi (mahsulot tanlanmagan)", "Не выдаётся на кассе (нет товара)", "Not set up for the till")
    } else if !r.in_stock {
        tr("Tugagan", "Закончился", "Out of stock")
    } else if r.locked_by_level {
        tr("Daraja yetmaydi", "Не хватает уровня", "Level too low")
    } else if r.limit_reached {
        tr("Limit tugagan", "Лимит исчерпан", "Limit reached")
    } else if !r.affordable {
        let n = som(r.coins_needed.max(r.points_cost));
        return Some(match crate::i18n::language().as_str() {
            "ru" => format!("Не хватает {} монет", som(r.coins_needed)),
            "en" => format!("{} more coins needed", som(r.coins_needed)),
            "tr" => format!("{} jeton daha gerekli", som(r.coins_needed)),
            _ => format!("Yana {} tanga kerak", if r.coins_needed > 0 { som(r.coins_needed) } else { n }),
        });
    } else if r.min_order_uzs > order_sum {
        return Some(match crate::i18n::language().as_str() {
            "ru" => format!("Заказ меньше {} сум", som(r.min_order_uzs)),
            "en" => format!("Order under {} so'm", som(r.min_order_uzs)),
            "tr" => format!("Sipariş {} so'm altında", som(r.min_order_uzs)),
            _ => format!("Buyurtma {} soʻmdan kam", som(r.min_order_uzs)),
        });
    } else if !r.can_redeem {
        tr("Hozir olib boʻlmaydi", "Сейчас недоступно", "Not available now")
    } else {
        return None;
    };
    Some(why.to_string())
}

/// The member card on the ticket and on the sheet.
pub(super) fn member_card(member: Option<&MemberLookup>) -> MemberData {
    let Some(m) = member else {
        return MemberData::default();
    };
    let coins = m.coins.as_ref();
    let level = coins.and_then(|c| c.effective_level.as_ref().or(c.level.as_ref()));
    let name = coins
        .and_then(|c| c.name.clone())
        .or_else(|| m.client.as_ref().and_then(|c| c.name.clone()))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| mask_phone(&m.phone));
    MemberData {
        attached: true,
        name: name.into(),
        phone: mask_phone(&m.phone).into(),
        level: match (coins, level) {
            (Some(c), Some(l)) if c.found => l.name.clone().into(),
            (Some(_), _) => tr("Yangi", "Новый", "New"),
            (None, _) => tr("Oflayn", "Офлайн", "Offline"),
        },
        level_tone: level_tone(level.map_or(0, |l| l.index)),
        balance: coins.map_or_else(|| "—".to_string(), |c| Money::from_sum(c.balance).display()).into(),
        earn: "".into(),
        gifts: coins.map_or(0, |c| c.active_gifts as i32),
        offline: coins.is_none(),
    }
}

pub(super) fn level_tone(index: i64) -> slint::Color {
    hex(match index {
        0 => 0xC08A5B,
        1 => 0xB8C2CC,
        2 => 0xF0B429,
        3 => 0x8FD3FF,
        _ => 0xE5B8FF,
    })
}

/// What the typed digits are: 9 (or 998 + 9) = a phone, 11 = a Smart Coin
/// code without its "SC".
fn entry_kind(digits: &str) -> &'static str {
    match digits.len() {
        9 => "phone",
        12 if digits.starts_with("998") => "phone",
        11 => "code",
        _ => "",
    }
}

/// "901234567" -> "90 123 45 67"; "14622033711" -> "SC 1462 2033 711".
fn pretty_entry(d: &str) -> String {
    if d.len() == 11 && !d.starts_with("998") {
        let groups: Vec<&str> = [&d[..4], &d[4..8], &d[8..]].into_iter().collect();
        return format!("SC {}", groups.join(" "));
    }
    let (prefix, rest) = if d.len() > 9 && d.starts_with("998") { ("+998 ", &d[3..]) } else { ("", d) };
    let mut out = String::from(prefix);
    for (i, ch) in rest.chars().enumerate() {
        if matches!(i, 2 | 5 | 7) {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Perk lines read back from the till carry their detail text, not the key.
fn perk_key(text: &str) -> &str {
    match text {
        MEMBER_PRICE | FREE_SAUCE | DRINK_UPSIZE => text,
        t if t.contains("narxi") || t.contains("Aʼzolar") => MEMBER_PRICE,
        t if t.contains("sous") => FREE_SAUCE,
        t if t.contains("kattalashtirish") => DRINK_UPSIZE,
        t => t,
    }
}

fn perk_label(perk: &str) -> SharedString {
    match perk {
        MEMBER_PRICE => tr("Aʼzolar narxi", "Цена для участников", "Member price"),
        FREE_SAUCE => tr("Bepul sous", "Бесплатный соус", "Free sauce"),
        _ => tr("Bepul kattalashtirish", "Бесплатное увеличение", "Free upsize"),
    }
}

fn trim_float(x: f64) -> String {
    if x.fract() == 0.0 { format!("{}", x as i64) } else { format!("{x:.1}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_entries_are_read_and_shown() {
        assert_eq!(entry_kind("901234567"), "phone");
        assert_eq!(entry_kind("998901234567"), "phone");
        assert_eq!(entry_kind("14622033711"), "code");
        assert_eq!(entry_kind("9012"), "");
        assert_eq!(pretty_entry("901234567"), "90 123 45 67");
        assert_eq!(pretty_entry("998901234567"), "+998 90 123 45 67");
        assert_eq!(pretty_entry("14622033711"), "SC 1462 2033 711");
        assert_eq!(perk_key("Aʼzolar narxi"), MEMBER_PRICE);
    }
}
