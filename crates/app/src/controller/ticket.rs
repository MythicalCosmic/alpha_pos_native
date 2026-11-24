//! The menu and the order being built: categories, search, the ticket's
//! lines, and creating the order on the till (which sends it to the kitchen).

use crate::errors::Say;
use std::rc::Rc;

use alpha_pos_api::{ApiError, NewCustomer, NewItem, NewOrder, Till};
use alpha_pos_core::Money;
use alpha_pos_core::model::OrderType;
use alpha_pos_core::ticket::{LineKind, Minus, Ticket};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{App, sync_rows};
use crate::i18n::tr;
use crate::menu::{icon_for, initials};
use crate::worker::{Lane, spawn};
use crate::{AppWindow, CategoryData, Icons, LineData, OrderState, PageChip, ProductData, SegmentItem};

/// Orders open at once on one till, the one on screen included.
const MAX_PAGES: usize = 5;

/// What the till keeps as a delivery's address: the typed text, then the
/// point picked on the map as coordinates and a link (the courier opens it on
/// a phone; the receipt prints it). An older point in the text is replaced.
pub(super) fn delivery_address(typed: &str, location: Option<(f64, f64)>) -> Option<String> {
    let typed: Vec<&str> = typed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && (location.is_none() || !(l.starts_with("GPS:") || l.starts_with("https://maps.google.com/"))))
        .collect();
    let mut lines: Vec<String> = typed.iter().map(|l| l.to_string()).collect();
    if let Some(p) = location {
        lines.push(format!("GPS: {}", super::map::coords_text(p)));
        lines.push(super::map::map_link(p));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let order = ui.global::<OrderState>();
    order.set_categories(ModelRc::from(app.categories.clone()));
    order.set_products(ModelRc::from(app.products.clone()));
    order.set_lines(ModelRc::from(app.lines.clone()));
    order.set_photo_mode(app.settings.borrow().photo_tiles);
    order.set_columns(app.settings.borrow().columns as i32);
    app.render_order_types();
    let t = app.default_order_type();
    app.s.borrow_mut().ticket.order_type = t;

    on!(app, order, on_pick_category, |app, id| app.pick_category(id as i64));
    on!(app, order, on_new_page, |app| app.new_page());
    on!(app, order, on_open_page, |app, no| app.open_page(no.max(0) as u32));
    on!(app, order, on_search_edited, |app, q| app.search(&q));
    on!(app, order, on_add_product, |app, id| app.add_product(id as i64));
    on!(app, order, on_tile_tapped, |app, id| app.tile_tapped(id as i64));
    on!(app, order, on_pick_size, |app, id| {
        app.ui().global::<OrderState>().set_sizes_open(false);
        app.add_product(id as i64);
    });
    on!(app, order, on_line_tapped, |app, key| app.select_line(key as u64));
    on!(app, order, on_line_note, |app, key| app.open_line_note(key as u64));
    on!(app, order, on_line_minus, |app, key| app.line_minus(key as u64));
    on!(app, order, on_line_plus, |app, key| app.line_plus(key as u64));
    on!(app, order, on_pick_order_type, |app, i| app.pick_order_type(i));
    on!(app, order, on_hold, |app| app.send_to_kitchen());
    on!(app, order, on_clear, |app| app.clear_ticket());
}

/// The smallest tab number no waiting order has.
fn free_page_no(pages: &[super::Parked]) -> u32 {
    (1..).find(|n| !pages.iter().any(|p| p.no == *n)).unwrap_or(1)
}

impl App {
    pub(super) fn render_order_types(&self) {
        let ui = self.ui();
        let icons = ui.global::<Icons>();
        ui.global::<OrderState>().set_order_types(ModelRc::new(VecModel::from(vec![
            SegmentItem { label: crate::i18n::order_type_label(OrderType::Hall), icon: icons.get_utensils() },
            SegmentItem { label: crate::i18n::order_type_label(OrderType::Pickup), icon: icons.get_shopping_bag() },
            SegmentItem { label: crate::i18n::order_type_label(OrderType::Delivery), icon: icons.get_bike() },
        ])));
    }

    // --- the menu -----------------------------------------------------------

    fn pick_category(&self, id: i64) {
        {
            let mut s = self.s.borrow_mut();
            s.category = id;
            s.query.clear();
        }
        self.ui().global::<OrderState>().set_search("".into());
        self.render_categories();
        self.render_products();
    }

    pub(super) fn search(&self, q: &str) {
        self.s.borrow_mut().query = q.to_string();
        self.render_products();
    }

    /// Adds one of a dish (from a chip, a repeated order).
    pub(super) fn add_product_by_id(self: &Rc<Self>, id: i64) {
        self.add_product(id);
    }

    fn add_product(self: &Rc<Self>, id: i64) {
        let product = {
            let s = self.s.borrow();
            s.menu.as_ref().and_then(|m| m.product(id)).cloned()
        };
        let Some(product) = product else { return };
        if self.s.borrow().creating {
            return; // the draft is on its way to the till
        }
        if !self.s.borrow().ticket.is_draft() {
            // An order already on the till: add straight to it.
            let (order_id, serial) = {
                let s = self.s.borrow();
                (s.ticket.order_id.unwrap_or_default(), s.ticket.serial)
            };
            let till = self.till();
            let weak = Rc::downgrade(self);
            spawn(
                Lane::Order,
                move || till.add_item(order_id, id, 1).and_then(|_| till.order(order_id)),
                move |res| {
                    if let Some(app) = weak.upgrade() {
                        match res {
                            Ok(order) if app.same_ticket(serial) => {
                                app.s.borrow_mut().ticket.sync_from(&order);
                                app.render_ticket();
                                app.render_products();
                                // The kitchen cooks the added dish too.
                                app.print_kitchen_added(&order, id, 1);
                            }
                            Ok(order) => {
                                log::info!("dish added to order #{}, the ticket had changed meanwhile", order.number());
                                app.print_kitchen_added(&order, id, 1);
                            }
                            Err(e) => app.fail(&e),
                        }
                    }
                },
            );
            return;
        }
        let key = self.s.borrow_mut().ticket.add(&product);
        let new_line = self.s.borrow().ticket.line(key).is_some_and(|l| l.qty == 1);
        {
            let mut s = self.s.borrow_mut();
            s.fresh = new_line.then_some(key);
            s.selected = Some(key);
        }
        self.render_ticket();
        self.render_products();
    }

    // --- the ticket ---------------------------------------------------------

    fn select_line(&self, key: u64) {
        {
            let mut s = self.s.borrow_mut();
            s.selected = if s.selected == Some(key) { None } else { Some(key) };
        }
        self.render_ticket();
    }

    fn line_plus(self: &Rc<Self>, key: u64) {
        if self.s.borrow().ticket.is_draft() {
            self.s.borrow_mut().ticket.plus(key);
            self.render_ticket();
            self.render_products();
            return;
        }
        // Counted here first, so two quick taps send 2 and 3, not 2 twice.
        let (order_id, item, qty, product) = {
            let mut s = self.s.borrow_mut();
            if !s.ticket.plus(key) {
                return;
            }
            let order_id = s.ticket.order_id.unwrap_or_default();
            let Some(l) = s.ticket.line(key) else { return };
            (order_id, l.item_id, l.qty, l.product_id)
        };
        self.render_ticket();
        if let Some(item) = item {
            // The kitchen gets a ticket for the one more.
            self.edit_on_till_with(move |till| till.set_quantity(order_id, item, qty), order_id, Some((product, 1)));
        }
    }

    fn line_minus(self: &Rc<Self>, key: u64) {
        if self.s.borrow().ticket.is_draft() {
            let removed = self.s.borrow_mut().ticket.minus(key);
            if let Minus::Removed(line) = removed
                && let LineKind::Gift { code } = line.kind
            {
                self.s.borrow_mut().pending_gift_codes.retain(|c| *c != code);
            }
            self.render_ticket();
            self.render_products();
            return;
        }
        let (order_id, item, qty, gift) = {
            let s = self.s.borrow();
            let Some(l) = s.ticket.line(key) else { return };
            let gift = match &l.kind {
                LineKind::Gift { code } => Some(code.clone()),
                _ => None,
            };
            (s.ticket.order_id.unwrap_or_default(), l.item_id, l.qty, gift)
        };
        let Some(item) = item else { return };
        if qty > 1 && gift.is_none() {
            self.s.borrow_mut().ticket.minus(key);
            self.render_ticket();
            self.edit_on_till(move |till| till.set_quantity(order_id, item, qty - 1), order_id);
        } else {
            // A gift line goes back to the member after the line is removed.
            self.edit_on_till(
                move |till| {
                    till.remove_item(order_id, item)?;
                    if let Some(code) = gift {
                        till.release_gift(order_id, &code)?;
                    }
                    Ok(())
                },
                order_id,
            );
        }
    }

    /// Runs an edit of an order that is already on the till, then re-reads it.
    pub(super) fn edit_on_till(self: &Rc<Self>, edit: impl FnOnce(&Till) -> alpha_pos_api::Result<()> + Send + 'static, order_id: i64) {
        self.edit_on_till_with(edit, order_id, None);
    }

    /// Re-reads an order on the till onto the ticket, if it is still there.
    fn reload_ticket(self: &Rc<Self>, order_id: i64) {
        let till = self.till();
        let weak = Rc::downgrade(self);
        let serial = self.s.borrow().ticket.serial;
        spawn(
            Lane::Side,
            move || till.order(order_id),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if let Ok(order) = res
                    && app.same_ticket(serial)
                {
                    app.s.borrow_mut().ticket.sync_from(&order);
                    app.render_ticket();
                    app.render_products();
                }
            },
        );
    }

    /// As `edit_on_till`; `added` (dish, how many) prints a kitchen ticket
    /// for what was added once the till took it.
    pub(super) fn edit_on_till_with(
        self: &Rc<Self>,
        edit: impl FnOnce(&Till) -> alpha_pos_api::Result<()> + Send + 'static,
        order_id: i64,
        added: Option<(i64, i64)>,
    ) {
        let till = self.till();
        let weak = Rc::downgrade(self);
        let serial = self.s.borrow().ticket.serial;
        spawn(
            Lane::Order,
            move || {
                edit(&till)?;
                // Removing the last line deletes an unpaid order on the till.
                match till.order(order_id) {
                    Ok(o) => Ok(Some(o)),
                    Err(e) if e.status() == Some(404) => Ok(None),
                    Err(e) => Err(e),
                }
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                if let (Ok(Some(order)), Some((product, qty))) = (&res, added) {
                    app.print_kitchen_added(order, product, qty);
                }
                if !app.same_ticket(serial) {
                    // The cashier is on another ticket now; the till has the edit.
                    if let Err(e) = res {
                        app.fail(&e);
                    }
                    return;
                }
                match res {
                    Ok(Some(order)) => app.s.borrow_mut().ticket.sync_from(&order),
                    Ok(None) => app.new_ticket(),
                    Err(e) => {
                        app.fail(&e);
                        // Show the till's truth again after a refused edit.
                        app.reload_ticket(order_id);
                    }
                }
                app.render_ticket();
                app.render_products();
            },
        );
    }

    fn pick_order_type(self: &Rc<Self>, i: i32) {
        let t = match i {
            1 => OrderType::Pickup,
            2 => OrderType::Delivery,
            _ => OrderType::Hall,
        };
        if self.is_operator() && t != OrderType::Delivery {
            // The segment snaps back: operators take deliveries only.
            self.render_ticket();
            self.toast(&tr("Operator faqat yetkazib berish buyurtmalarini oladi", "Оператор принимает только доставку", "Operators take delivery orders only"), "bad");
            return;
        }
        let on_till = {
            let mut s = self.s.borrow_mut();
            s.ticket.order_type = t;
            s.ticket.order_id
        };
        if let Some(order_id) = on_till {
            self.edit_on_till(move |till| till.set_type(order_id, t), order_id);
        }
    }

    /// "Clear" empties a draft. An order already on the till stays there
    /// (it is cancelled from the orders screen); the ticket just lets go of it.
    fn clear_ticket(&self) {
        if self.s.borrow().creating {
            return;
        }
        self.new_ticket();
        self.render_ticket();
        self.render_products();
    }

    /// Starts an empty ticket, or brings back the draft that was set aside
    /// while an order from the board was on the ticket.
    pub(super) fn new_ticket(&self) {
        let mut s = self.s.borrow_mut();
        s.from_board = false;
        if let Some(p) = s.pages.pop() {
            s.ticket = p.ticket;
            s.member = p.member;
            s.pending_gift_codes = p.gifts;
            s.page_no = p.no;
            s.selected = None;
            s.fresh = None;
            s.discount = None;
            return;
        }
        drop(s);
        let t = self.default_order_type();
        let mut s = self.s.borrow_mut();
        s.ticket = Ticket::new(t);
        s.page_no = 1;
        s.member = None;
        s.pending_gift_codes.clear();
        s.selected = None;
        s.fresh = None;
        s.discount = None;
        drop(s);
        self.clear_history();
    }

    /// An empty ticket for someone new (a caller); a draft being built is set
    /// aside and comes back afterwards, as with orders from the board.
    pub(super) fn fresh_ticket_keeping_draft(&self) {
        let t = self.default_order_type();
        let mut s = self.s.borrow_mut();
        if s.ticket.is_draft() && !s.ticket.is_empty() {
            let ticket = std::mem::replace(&mut s.ticket, Ticket::new(t));
            let member = s.member.take();
            let gifts = std::mem::take(&mut s.pending_gift_codes);
            let no = s.page_no;
            s.pages.push(super::Parked { ticket, member, gifts, no });
        } else {
            s.ticket = Ticket::new(t);
            s.member = None;
            s.pending_gift_codes.clear();
        }
        s.page_no = free_page_no(&s.pages);
        s.selected = None;
        s.fresh = None;
        s.discount = None;
    }

    /// "+": the order being built waits on its tab and an empty one starts,
    /// for the next customer. Sending or paying that one brings the first back.
    fn new_page(self: &Rc<Self>) {
        {
            let s = self.s.borrow();
            if s.creating || !s.ticket.is_draft() || s.ticket.is_empty() {
                return;
            }
            if s.pages.len() + 1 >= MAX_PAGES {
                drop(s);
                self.toast(
                    &tr("Bir vaqtda 5 tadan ortiq buyurtma ochib boʻlmaydi", "Одновременно можно открыть не больше 5 заказов", "At most 5 orders can be open at once"),
                    "bad",
                );
                return;
            }
        }
        self.fresh_ticket_keeping_draft();
        self.clear_history();
        self.render_ticket();
        self.render_products();
        log::info!("order tab {} opened ({} waiting)", self.s.borrow().page_no, self.s.borrow().pages.len());
    }

    /// A tab: its order comes back on screen and the one there waits on its
    /// own tab. An empty draft just closes; an order already on the till
    /// stays there (the orders board has it).
    fn open_page(self: &Rc<Self>, no: u32) {
        {
            let mut s = self.s.borrow_mut();
            if s.creating || (s.page_no == no && s.ticket.is_draft()) {
                return;
            }
            let Some(i) = s.pages.iter().position(|p| p.no == no) else { return };
            let page = s.pages.remove(i);
            let ticket = std::mem::replace(&mut s.ticket, page.ticket);
            let member = std::mem::replace(&mut s.member, page.member);
            let gifts = std::mem::replace(&mut s.pending_gift_codes, page.gifts);
            if ticket.is_draft() && !ticket.is_empty() {
                let no = s.page_no;
                s.pages.push(super::Parked { ticket, member, gifts, no });
            }
            s.page_no = page.no;
            s.from_board = false;
            s.selected = None;
            s.fresh = None;
            s.discount = None;
        }
        self.clear_history();
        self.render_ticket();
        self.render_products();
    }

    /// Creates the draft on the till (it goes to the kitchen), applies the
    /// Smart Coin gifts and perks that were waiting, then re-reads it.
    pub(super) fn create_on_till(self: &Rc<Self>, then: impl FnOnce(&Rc<App>) + 'static) {
        // One create at a time: a second tap on Pay or Send while the first
        // is on its way would make a second order.
        if self.s.borrow().creating {
            return;
        }
        // An operator's delivery needs the customer's phone and where it goes:
        // a typed address or a point on the map (either is enough).
        if self.is_operator() {
            let (phone, place) = {
                let s = self.s.borrow();
                (s.ticket.phone.is_some(), !s.ticket.address.trim().is_empty() || s.ticket.location.is_some())
            };
            if !phone || !place {
                self.open_details();
                let ui = self.ui();
                let d = ui.global::<crate::Details>();
                d.set_error(tr(
                    "Mijozning telefoni va manzili kerak: manzilni yozing yoki xaritada belgilang",
                    "Нужны телефон и адрес клиента: напишите адрес или отметьте его на карте",
                    "The customer's phone and address are needed: type the address or pick it on the map",
                ));
                return;
            }
        }
        let (new_order, gifts, perks) = {
            let s = self.s.borrow();
            let t = &s.ticket;
            let items: Vec<NewItem> = t.create_items().into_iter().map(|(product_id, quantity, detail)| NewItem { product_id, quantity, detail }).collect();
            if items.is_empty() {
                return;
            }
            let name = (!t.customer_name.is_empty()).then(|| t.customer_name.clone());
            let customer = (t.phone.is_some() || name.is_some()).then(|| NewCustomer { phone: t.phone.clone(), name });
            let note = (!t.note.is_empty()).then(|| t.note.clone());
            let address = (t.order_type == OrderType::Delivery).then(|| delivery_address(&t.address, t.location)).flatten();
            let perks: Vec<(String, i64)> = t
                .pending_smart_coin()
                .iter()
                .filter_map(|l| match &l.kind {
                    LineKind::Perk { perk } => Some((perk.clone(), l.product_id)),
                    _ => None,
                })
                .collect();
            (NewOrder { items, order_type: t.order_type, customer, order_note: note, delivery_address: address }, s.pending_gift_codes.clone(), perks)
        };
        // The same draft sent again after no answer reuses its key: if the
        // first attempt reached the till, the till answers with that order
        // instead of making a second one.
        let fingerprint = serde_json::to_string(&(&new_order, &gifts, &perks)).unwrap_or_default();
        let key = {
            let mut s = self.s.borrow_mut();
            let key = match &s.create_key {
                Some((k, f)) if *f == fingerprint => k.clone(),
                _ => alpha_pos_api::new_key(),
            };
            s.create_key = Some((key.clone(), fingerprint));
            s.creating = true;
            s.ticket.location_sent = s.ticket.location;
            key
        };
        let serial = self.s.borrow().ticket.serial;
        self.ui().global::<OrderState>().set_sending(true);
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Order,
            move || {
                let created = till.create_order(&new_order, &key)?;
                let mut problems = Vec::new();
                for code in &gifts {
                    if let Err(e) = till.add_gift(created.order_id, code) {
                        problems.push(format!("{code}: {}", e.say()));
                    }
                }
                for (perk, product) in &perks {
                    if let Err(e) = till.add_perk(created.order_id, perk, *product) {
                        problems.push(e.say());
                    }
                }
                Ok::<_, ApiError>((till.order(created.order_id)?, problems))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                app.s.borrow_mut().creating = false;
                app.ui().global::<OrderState>().set_sending(false);
                match res {
                    Ok((order, problems)) => {
                        app.s.borrow_mut().create_key = None;
                        log::info!("order #{} (id {}) created: {} dishes", order.number(), order.id, order.items.len());
                        // The order is on the till: the kitchen cooks it
                        // whatever the cashier is looking at now.
                        app.print_kitchen(&order);
                        app.print_on_send(&order);
                        if let Some(phone) = order.phone_number.as_deref().filter(|p| !p.is_empty()) {
                            app.tell_phones_order(phone, order.id);
                        }
                        if !app.same_ticket(serial) {
                            log::info!("order #{} was created after its ticket was set aside", order.number());
                            return;
                        }
                        {
                            let mut s = app.s.borrow_mut();
                            s.ticket.sync_from(&order);
                            s.pending_gift_codes.clear();
                        }
                        if !problems.is_empty() {
                            app.toast(&problems.join(" · "), "bad");
                        }
                        app.render_ticket();
                        app.render_products();
                        then(&app);
                    }
                    Err(e) => {
                        // No answer (or still working): the next try reuses the
                        // key. A refusal means the request itself was wrong.
                        let retry = e.is_network() || e.code() == Some("COMMAND_IN_PROGRESS");
                        if !retry {
                            app.s.borrow_mut().create_key = None;
                        }
                        log::warn!("creating the order failed ({}): {e}", if retry { "the next try reuses its key" } else { "refused" });
                        app.fail(&e);
                    }
                }
            },
        );
    }

    fn send_to_kitchen(self: &Rc<Self>) {
        if !self.s.borrow().ticket.is_draft() {
            self.new_ticket();
            self.render_ticket();
            self.render_products();
            return;
        }
        self.create_on_till(|app| {
            let number = app.s.borrow().ticket.number.clone().unwrap_or_default();
            app.toast(&format!("#{number} {}", tr("oshxonaga yuborildi · toʻlov keyin", "на кухне · оплата позже", "sent to the kitchen · pay later")), "good");
            app.new_ticket();
            app.render_ticket();
            app.render_products();
        });
    }

    // --- state -> screens ---------------------------------------------------

    pub(super) fn render_categories(&self) {
        let ui = self.ui();
        let icons = ui.global::<Icons>();
        let s = self.s.borrow();
        let Some(menu) = s.menu.as_ref() else { return };
        // "All" first (as Smart POS's "Barchasi"): dishes without a category are only there.
        let all = CategoryData {
            id: crate::menu::ALL as i32,
            name: tr("Barchasi", "Все", "All"),
            icon: icons.get_layout_grid(),
            tone: menu.tone(None),
            count: menu.count(crate::menu::ALL) as i32,
        };
        let rows: Vec<CategoryData> = std::iter::once(all)
            .chain(menu.categories.iter().map(|c| CategoryData {
                id: c.id as i32,
                name: c.name.clone().into(),
                icon: icon_for(&c.name, &icons),
                tone: menu.tone(Some(c.id)),
                count: menu.count(c.id) as i32,
            }))
            .collect();
        sync_rows(&self.categories, rows);
        ui.global::<OrderState>().set_category(s.category as i32);
    }

    pub(super) fn render_products(&self) {
        let ui = self.ui();
        let icons = ui.global::<Icons>();
        let s = self.s.borrow();
        let Some(menu) = s.menu.as_ref() else { return };
        // Each dish wears its category's icon on the tile.
        let icon_of: std::collections::HashMap<i64, slint::Image> = menu.categories.iter().map(|c| (c.id, icon_for(&c.name, &icons))).collect();
        let list = if s.query.trim().is_empty() { menu.in_category(s.category) } else { menu.search(&s.query) };
        let member_price = s
            .member
            .as_ref()
            .and_then(|m| m.coins.as_ref())
            .and_then(|c| c.perks.as_ref())
            .and_then(|p| p.member_price.as_ref())
            .and_then(|mp| mp.product_id.map(|id| (id, mp.member_price)));
        // A dish's sizes make one tile; its tap asks which size.
        let tiles = crate::menu::group_sizes(list);
        let mut groups = std::collections::HashMap::new();
        let rows: Vec<ProductData> = tiles
            .iter()
            .map(|tile| {
                let p = tile[0];
                let icon = p.category_id.and_then(|c| icon_of.get(&c).cloned()).unwrap_or_default();
                if tile.len() > 1 {
                    groups.insert(p.id, tile.iter().map(|x| x.id).collect::<Vec<_>>());
                    let base = crate::menu::split_size(&p.name).map_or_else(|| p.name.clone(), |s| s.0);
                    let from = tile.iter().map(|x| x.price).min().unwrap_or(p.price);
                    return ProductData {
                        id: p.id as i32,
                        name: crate::menu::capitalized(&base).into(),
                        price: tr("{} dan", "от {}", "from {}").replace("{}", &from.display()).into(),
                        photo: Default::default(),
                        icon,
                        sizes: tile.len() as i32,
                        tone: menu.tone(p.category_id),
                        badge: "".into(),
                        sold_out: false,
                        in_cart: tile.iter().map(|x| s.ticket.count(x.id)).sum::<i64>() as i32,
                        member_price: "".into(),
                        initials: initials(&base).into(),
                    };
                }
                ProductData {
                    id: p.id as i32,
                    name: crate::menu::capitalized(&p.name).into(),
                    price: p.price.display().into(),
                    photo: Default::default(),
                    icon,
                    sizes: 0,
                    tone: menu.tone(p.category_id),
                    badge: "".into(),
                    sold_out: false,
                    in_cart: s.ticket.count(p.id) as i32,
                    member_price: member_price.filter(|(id, _)| *id == p.id).map(|(_, m)| m.display()).unwrap_or_default().into(),
                    initials: initials(&p.name).into(),
                }
            })
            .collect();
        drop(s);
        self.s.borrow_mut().tile_groups = groups;
        sync_rows(&self.products, rows);
    }

    /// A tap on a menu tile: a dish goes on the ticket; a dish in sizes asks
    /// which size first.
    fn tile_tapped(self: &Rc<Self>, id: i64) {
        let members = self.s.borrow().tile_groups.get(&id).cloned();
        let Some(members) = members.filter(|m| m.len() > 1) else {
            self.add_product(id);
            return;
        };
        let (title, options) = {
            let s = self.s.borrow();
            let Some(menu) = s.menu.as_ref() else { return };
            let products: Vec<_> = members.iter().filter_map(|m| menu.product(*m)).collect();
            let title = products.first().and_then(|p| crate::menu::split_size(&p.name)).map(|s| crate::menu::capitalized(&s.0)).unwrap_or_default();
            let options: Vec<crate::SizeOption> = products
                .iter()
                .map(|p| crate::SizeOption {
                    id: p.id as i32,
                    label: crate::menu::split_size(&p.name).map_or_else(|| p.name.clone(), |s| s.1).into(),
                    price: p.price.display().into(),
                    in_cart: s.ticket.count(p.id) as i32,
                })
                .collect();
            (title, options)
        };
        let ui = self.ui();
        let order = ui.global::<OrderState>();
        order.set_sizes_title(title.into());
        order.set_size_options(ModelRc::new(VecModel::from(options)));
        order.set_sizes_open(true);
    }

    pub(super) fn render_ticket(&self) {
        let ui = self.ui();
        let order = ui.global::<OrderState>();
        let mut s = self.s.borrow_mut();
        let fresh = s.fresh.take();
        let t = &s.ticket;
        let rows: Vec<LineData> = t
            .lines
            .iter()
            .map(|l| LineData {
                id: l.key as i32,
                name: l.name.clone().into(),
                detail: match &l.kind {
                    LineKind::Normal => l.detail.clone(),
                    LineKind::Gift { .. } if l.item_id.is_none() => {
                        tr("Buyurtma yuborilganda olinadi", "Будет получен при отправке", "Claimed when the order is sent").to_string()
                    }
                    _ => String::new(),
                }
                .into(),
                qty: l.qty as i32,
                unit_price: l.unit.display().into(),
                total: l.total().display().into(),
                kind: match l.kind {
                    LineKind::Normal => "",
                    LineKind::Gift { .. } => "gift",
                    LineKind::Perk { .. } => "perk",
                }
                .into(),
                fresh: fresh == Some(l.key),
            })
            .collect();
        sync_rows(&self.lines, rows);
        order.set_selected_line(s.selected.map_or(-1, |k| k as i32));
        let label = match &t.number {
            Some(n) => format!("{} #{n}", tr("Buyurtma", "Заказ", "Order")),
            None => tr("Yangi buyurtma", "Новый заказ", "New order").to_string(),
        };
        order.set_order_label(label.into());
        order.set_order_tag(if t.is_draft() { "".into() } else { tr("Oshxonada", "На кухне", "In the kitchen") });
        order.set_order_type(match t.order_type {
            OrderType::Hall => 0,
            OrderType::Pickup => 1,
            OrderType::Delivery => 2,
        });
        // The customer's phone and address, and the kitchen note, on the ticket.
        order.set_ticket_draft(t.is_draft());
        order.set_is_delivery(t.order_type == OrderType::Delivery);
        let phone = t.phone.as_deref().map(crate::receipts::pretty_phone).unwrap_or_default();
        let place = {
            let typed: Vec<&str> = t.address.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("GPS:") && !l.starts_with("http")).collect();
            if !typed.is_empty() {
                typed.join(", ")
            } else if t.location.is_some() {
                tr("Xaritada belgilangan joy", "Точка на карте", "The point on the map").to_string()
            } else {
                String::new()
            }
        };
        order.set_customer_line([phone, place].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ").into());
        order.set_note_line(t.note.trim().to_string().into());
        order.set_subtotal(t.subtotal().display().into());
        let discount = t.subtotal() - t.total();
        order.set_discount(if discount > Money::ZERO { (-discount).display().into() } else { "".into() });
        order.set_coins_earn("".into());
        order.set_total(t.total().display().into());
        order.set_can_pay(!t.is_empty() && !t.paid);
        order.set_member(super::member::member_card(s.member.as_ref()));
        // The tabs: every waiting order and the one on screen, by number.
        let mut chips: Vec<PageChip> = s
            .pages
            .iter()
            .map(|p| PageChip { no: p.no as i32, label: format!("{} · {}", p.no, p.ticket.total().display()).into(), active: false })
            .collect();
        if !chips.is_empty() {
            chips.push(match &t.number {
                Some(n) if !t.is_draft() => PageChip { no: 0, label: format!("#{n}").into(), active: true },
                _ => PageChip { no: s.page_no as i32, label: format!("{} · {}", s.page_no, t.total().display()).into(), active: true },
            });
            chips.sort_by_key(|c| if c.no == 0 { i32::MAX } else { c.no });
        }
        order.set_pages(ModelRc::new(VecModel::from(chips)));
        order.set_can_new_page(t.is_draft() && !t.is_empty() && !s.creating);
        drop(s);
        self.render_display();
    }
}
