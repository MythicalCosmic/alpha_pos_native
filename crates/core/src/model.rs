//! What the till sends, as Rust types. Every field the app does not strictly
//! need is optional or defaulted, so a newer backend never breaks the till.
//! Shapes: docs/research/till-api-map.md.

use serde::{Deserialize, Serialize};

use crate::money::Money;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Role {
    Admin,
    Manager,
    #[default]
    Cashier,
    Waiter,
    Chef,
    Courier,
    /// Call-centre staff: phone and Mini App orders only (the till shows
    /// them online and delivery orders, never the hall's).
    Operator,
    User,
    #[serde(other)]
    Other,
}

/// A person on the login picker (`GET /cashiers`).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Staff {
    pub id: i64,
    pub uuid: String,
    pub first_name: String,
    pub last_name: String,
    pub name: String,
    pub role: Role,
    pub is_manager: bool,
    pub on_shift: bool,
}

impl Staff {
    pub fn display_name(&self) -> String {
        let full = format!("{} {}", self.first_name.trim(), self.last_name.trim()).trim().to_string();
        if full.is_empty() { self.name.clone() } else { full }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct User {
    pub id: i64,
    pub uuid: String,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub role: Role,
    pub status: String,
    pub branch_id: Option<String>,
    pub permissions: Vec<String>,
}

impl User {
    pub fn can(&self, permission: &str) -> bool {
        matches!(self.role, Role::Admin | Role::Manager) || self.permissions.iter().any(|p| p == "*" || p == permission)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Login {
    pub token: String,
    pub user: User,
    pub active_shift: Option<Shift>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub slug: String,
    pub colors: Vec<String>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub price: Money,
    pub colors: Vec<String>,
    pub is_instant: bool,
    pub category_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Pagination {
    pub current_page: i64,
    pub total_pages: i64,
    pub per_page: i64,
    pub has_next: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum OrderType {
    #[default]
    Hall,
    Pickup,
    Delivery,
}

/// Read kindly: one order with a type this app does not know (a new bot, a
/// typo in a sync) must not make the whole page of orders unreadable; it
/// shows as dine in.
impl<'de> Deserialize<'de> for OrderType {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Option::<String>::deserialize(d)?.unwrap_or_default();
        Ok(match raw.trim().to_ascii_uppercase().as_str() {
            "PICKUP" | "TAKEAWAY" | "TAKE_AWAY" => OrderType::Pickup,
            "DELIVERY" => OrderType::Delivery,
            _ => OrderType::Hall,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum OrderStatus {
    Open,
    #[default]
    Preparing,
    Ready,
    Completed,
    #[serde(alias = "CANCELED")]
    Cancelled,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Origin {
    #[default]
    Pos,
    Qr,
    Telegram,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Ref {
    pub id: Option<i64>,
    pub name: Option<String>,
    pub phone: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PaymentLine {
    pub method: String,
    pub amount: Money,
}

/// One line on an order, from either the list or the detail shape.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct OrderItem {
    pub id: i64,
    #[serde(alias = "product__id")]
    pub product_id: Option<i64>,
    #[serde(alias = "product__name")]
    pub product_name: Option<String>,
    pub product: Option<ItemProduct>,
    /// The dish's category (list shape only): routes lines to kitchen printers.
    #[serde(alias = "product__category__id")]
    pub category_id: Option<i64>,
    pub quantity: i64,
    pub price: Money,
    pub subtotal: Option<Money>,
    pub detail: Option<String>,
    pub is_ready: bool,
    pub ready_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ItemProduct {
    pub id: i64,
    pub name: String,
}

impl OrderItem {
    pub fn name(&self) -> String {
        self.product.as_ref().map(|p| p.name.clone()).or_else(|| self.product_name.clone()).unwrap_or_default()
    }

    pub fn product(&self) -> Option<i64> {
        self.product.as_ref().map(|p| p.id).or(self.product_id)
    }

    /// Smart Coin gift and perk lines are one unit each; the till marks them
    /// only by the `detail` prefix.
    pub fn smart_coin_kind(&self) -> Option<SmartCoinLine> {
        let detail = self.detail.as_deref().unwrap_or("");
        let rest = detail.strip_prefix("Smart Coin ")?;
        if rest.starts_with("GIFT-") {
            Some(SmartCoinLine::Gift(rest.split_whitespace().next().unwrap_or(rest).to_string()))
        } else {
            Some(SmartCoinLine::Perk(rest.to_string()))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmartCoinLine {
    Gift(String),
    Perk(String),
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Order {
    pub id: i64,
    pub display_id: Option<serde_json::Value>,
    pub order_type: OrderType,
    pub order_origin: Origin,
    pub status: OrderStatus,
    pub is_paid: bool,
    pub phone_number: Option<String>,
    pub delivery_address: Option<String>,
    pub description: Option<String>,
    pub total_amount: Money,
    pub discount_percent: Option<Money>,
    pub payments: Vec<PaymentLine>,
    pub customer: Option<Ref>,
    pub cashier: Option<Ref>,
    pub delivery_person: Option<Ref>,
    /// The courier dispatched with the order (new courier flow).
    pub courier_assignment: Option<CourierAssignment>,
    pub items: Vec<OrderItem>,
    pub payment_requested_at: Option<String>,
    pub paid_at: Option<String>,
    pub ready_at: Option<String>,
    pub created_at: Option<String>,
}

/// The number the customer sees in the Telegram app, which the cloud writes
/// at the start of a Telegram order's note: "Telegram buyurtma #412 · To'lov:
/// naqd · …". The till's own number for these orders is not the customer's
/// (the cloud's number is not synced: every one arrives as 1).
pub fn telegram_number(description: Option<&str>) -> Option<String> {
    let rest = description?.trim_start().strip_prefix("Telegram buyurtma #")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

impl Order {
    /// The number people say out loud ("#128"); a Telegram order's is the
    /// one its customer was given in the app.
    pub fn number(&self) -> String {
        if self.order_origin == Origin::Telegram
            && let Some(n) = telegram_number(self.description.as_deref())
        {
            return n;
        }
        match &self.display_id {
            Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => self.id.to_string(),
        }
    }

    /// App orders with priority start with "⚡".
    pub fn priority(&self) -> bool {
        self.description.as_deref().is_some_and(|d| d.trim_start().starts_with('⚡'))
    }
}

/// A cashier's shift with its live stats (`/shifts/current`). Most numbers
/// can be null on the till (no financial evidence yet), so they are optional.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Shift {
    pub id: i64,
    pub uuid: String,
    pub status: String,
    pub user: Option<Ref>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub device_id: Option<String>,
    pub resumed: Option<bool>,
    pub duration_minutes: Option<i64>,
    pub total_orders: Option<i64>,
    pub total_revenue: Option<Money>,
    pub cash_collected: Option<Money>,
    pub card_collected: Option<Money>,
    pub payme_collected: Option<Money>,
    pub expenses_total: Option<Money>,
    pub expected_cash: Option<Money>,
    pub expected_cash_source: Option<String>,
    pub cancelled_count: Option<i64>,
    pub cancelled_amount: Option<Money>,
    pub avg_ticket: Option<Money>,
    pub items_sold: Option<i64>,
    pub variance: Option<Money>,
    pub reported: Option<Money>,
    pub peak_hour: Option<String>,
    pub avg_prep_time: Option<f64>,
}

/// One order in the kitchen queue (`/orders/chef-display`): preparing
/// orders of the last day, instant dishes left out, priority ones first.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ChefOrder {
    pub id: i64,
    pub display_id: Option<serde_json::Value>,
    pub chef_queue_number: Option<serde_json::Value>,
    pub priority: Option<serde_json::Value>,
    pub is_paid: bool,
    pub items: Vec<ChefItem>,
    pub items_ready: i64,
    pub items_total: i64,
    pub created_at: Option<String>,
    pub description: Option<String>,
}

impl ChefOrder {
    pub fn number(&self) -> String {
        if let Some(n) = telegram_number(self.description.as_deref()) {
            return n;
        }
        match &self.display_id {
            Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => self.id.to_string(),
        }
    }

    /// `priority` comes as a flag, a number or a label depending on the till.
    pub fn is_priority(&self) -> bool {
        match &self.priority {
            Some(serde_json::Value::Bool(b)) => *b,
            Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|v| v > 0.0),
            Some(serde_json::Value::String(t)) => !t.is_empty() && t != "0" && t != "false",
            _ => self.description.as_deref().is_some_and(|d| d.trim_start().starts_with('⚡')),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ChefItem {
    pub id: i64,
    pub product_name: String,
    pub quantity: i64,
    pub detail: Option<String>,
    pub is_ready: bool,
}

/// A customer's history (`/clients/lookup?phone=`).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ClientHistory {
    pub client: Option<Ref>,
    pub stats: ClientStats,
    /// The latest orders (up to 20), newest first.
    pub orders: Vec<Order>,
    /// What they order most (up to 8).
    pub frequent_products: Vec<FrequentProduct>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ClientStats {
    pub order_count: i64,
    pub total_spent: Option<Money>,
    pub last_order_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FrequentProduct {
    pub product_id: i64,
    pub name: String,
    pub times_ordered: i64,
    pub total_qty: i64,
}

/// A courier of the branch (`/api/couriers/`).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Courier {
    /// The number `/api/couriers/assign` takes.
    pub pk: i64,
    pub name: String,
    pub phone: Option<String>,
    pub vehicle: Option<String>,
    pub plate: Option<String>,
    pub online: bool,
}

/// Who carries an order, and how far they are.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CourierAssignment {
    pub pk: i64,
    pub name: String,
    pub phone: Option<String>,
    /// ASSIGNED, READY, PICKED_UP, ON_WAY or DELIVERED.
    pub step: String,
}

/// The "preparing / ready" board for the hall (`/orders/client-display`).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct QueueBoard {
    pub processing: Vec<QueueOrder>,
    pub finished: Vec<QueueOrder>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct QueueOrder {
    pub id: i64,
    pub display_id: Option<serde_json::Value>,
}

impl QueueOrder {
    pub fn number(&self) -> String {
        match &self.display_id {
            Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => self.id.to_string(),
        }
    }
}

/// Money paid out of the drawer during a shift.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Expense {
    pub id: i64,
    pub amount: Money,
    pub comment: Option<String>,
    pub category: Option<String>,
    pub recipient_user: Option<String>,
    pub recipient_supplier: Option<String>,
    pub created_at: Option<String>,
}

/// Who can receive money from the drawer (`/api/cashbox/recipients/search/`).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Recipients {
    pub users: Vec<RecipientUser>,
    pub suppliers: Vec<RecipientSupplier>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct RecipientUser {
    pub id: i64,
    pub name: String,
    pub role: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct RecipientSupplier {
    pub id: i64,
    pub name: String,
    pub balance: Option<Money>,
}

/// The person or supplier an expense was paid to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipient {
    User(i64),
    Supplier(i64),
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ExpenseCategory {
    pub id: i64,
    pub name: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PaymentMethod {
    pub code: String,
    pub label: String,
    pub color: Option<String>,
    pub sort_order: i64,
    pub is_active: bool,
}

/// `GET /coins/member`: the canonical phone, the local client and the live
/// Smart Coin card (null when the cloud did not answer).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct MemberLookup {
    pub phone: String,
    pub code_used: bool,
    pub client: Option<Ref>,
    pub online: bool,
    pub coins: Option<CoinCard>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CoinCard {
    pub found: bool,
    pub phone: String,
    pub name: Option<String>,
    pub claimed: bool,
    pub balance: i64,
    pub level: Option<Level>,
    pub effective_level: Option<Level>,
    pub active_gifts: i64,
    pub visit_days_90: i64,
    pub next_level_visits_needed: Option<i64>,
    pub today_special_name: Option<String>,
    pub today_multiplier: Option<serde_json::Value>,
    pub perks: Option<Perks>,
    pub subscriptions: Vec<Subscription>,
    /// The gift shop: what the member can take for coins right now (newer clouds).
    pub rewards: Vec<TillReward>,
}

/// A gift on the member's card at the till (`rewards` of the cloud card).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct TillReward {
    pub id: i64,
    pub name: String,
    pub names: std::collections::HashMap<String, String>,
    pub points_cost: i64,
    /// The gift goes only on an order of at least this much (so'm); 0 = any.
    pub min_order_uzs: i64,
    /// The level's name when one is needed.
    pub min_level: Option<String>,
    pub locked_by_level: bool,
    pub in_stock: bool,
    pub affordable: bool,
    pub limit_reached: bool,
    pub can_redeem: bool,
    pub coins_needed: i64,
    /// It has a 0-price till product, so the till can put it on the order.
    pub for_till: bool,
    /// The member linked Smart Coin in Telegram (only then coins can be spent).
    pub claimed: bool,
}

impl TillReward {
    /// The name in the cashier's language, falling back to Uzbek.
    pub fn name_in(&self, lang: &str) -> String {
        self.names.get(lang).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| self.name.clone())
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Level {
    pub index: i64,
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Perks {
    pub member_price: Option<MemberPricePerk>,
    pub free_sauce: Option<ProductsPerk>,
    pub drink_upsize: Option<ProductsPerk>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct MemberPricePerk {
    pub product_id: Option<i64>,
    pub name: String,
    pub member_price: Money,
    pub per_order: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct ProductsPerk {
    pub product_ids: Vec<i64>,
    pub category_ids: Vec<i64>,
    pub per_order: i64,
    pub min_subtotal: Option<Money>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Subscription {
    pub plan_name: String,
    pub ends_on: Option<String>,
    pub today_left: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_telegram_order_carries_its_customers_number() {
        let note = "Telegram buyurtma #412 · To'lov: naqd · Eshik qo'ng'irog'i ishlamaydi · Aziza (@aziza)";
        assert_eq!(telegram_number(Some(note)).as_deref(), Some("412"));
        assert_eq!(telegram_number(Some("Domofon 25")), None);
        assert_eq!(telegram_number(Some("Telegram buyurtma #")), None);
        assert_eq!(telegram_number(None), None);
        let mut order = Order { id: 9, display_id: Some(serde_json::json!(1)), order_origin: Origin::Telegram, description: Some(note.into()), ..Default::default() };
        assert_eq!(order.number(), "412");
        // Without the cloud's prefix: the till's number.
        order.description = Some("Eshik oldida".into());
        assert_eq!(order.number(), "1");
        // Only Telegram orders take it from the note.
        order.description = Some(note.into());
        order.order_origin = Origin::Pos;
        assert_eq!(order.number(), "1");
    }

    #[test]
    fn an_unknown_order_type_reads_as_dine_in() {
        let t = |v: serde_json::Value| serde_json::from_value::<OrderType>(v).unwrap();
        assert_eq!(t(serde_json::json!("DELIVERY")), OrderType::Delivery);
        assert_eq!(t(serde_json::json!("PICKUP")), OrderType::Pickup);
        assert_eq!(t(serde_json::json!("HALL")), OrderType::Hall);
        assert_eq!(t(serde_json::json!("SOMETHING_NEW")), OrderType::Hall);
        assert_eq!(t(serde_json::Value::Null), OrderType::Hall);
        assert_eq!(serde_json::to_value(OrderType::Pickup).unwrap(), serde_json::json!("PICKUP"));
    }

    #[test]
    fn reads_a_list_order_and_its_smart_coin_lines() {
        let json = r#"{"id": 9, "display_id": 128, "order_type": "PICKUP", "order_origin": "TELEGRAM",
            "status": "CANCELED", "is_paid": false, "total_amount": "48000.00",
            "description": "⚡ NAVBATSIZ · Oltin",
            "items": [{"id": 1, "product__id": 29, "product__name": "Burger", "quantity": 2, "price": "30000.00"},
                      {"id": 2, "product__id": 252, "product__name": "Sous", "quantity": 1, "price": "0.00",
                       "detail": "Smart Coin GIFT-7KQ2PZ"}],
            "brand_new_field": {"ignored": true}}"#;
        let order: Order = serde_json::from_str(json).unwrap();
        assert_eq!(order.number(), "128");
        assert_eq!(order.status, OrderStatus::Cancelled);
        assert_eq!(order.order_origin, Origin::Telegram);
        assert!(order.priority());
        assert_eq!(order.items[0].name(), "Burger");
        assert_eq!(order.items[0].product(), Some(29));
        assert_eq!(order.items[1].smart_coin_kind(), Some(SmartCoinLine::Gift("GIFT-7KQ2PZ".into())));
        assert_eq!(order.total_amount, Money::from_sum(48_000));
    }

    #[test]
    fn reads_an_offline_member_lookup() {
        let json = r#"{"phone": "998901234567", "code_used": true, "client": null, "online": false, "coins": null}"#;
        let m: MemberLookup = serde_json::from_str(json).unwrap();
        assert!(!m.online);
        assert!(m.coins.is_none());
    }

    #[test]
    fn a_shift_without_financial_evidence_still_reads() {
        let json = r#"{"id": 352, "status": "ACTIVE", "total_revenue": "1250000.00", "cash_collected": null,
            "cancelled_count": null, "items_sold": null, "avg_prep_time": 312.5, "peak_hour": "13:00-14:00",
            "expected_cash": null, "expected_cash_source": "UNAVAILABLE", "reconciliation": null}"#;
        let shift: Shift = serde_json::from_str(json).unwrap();
        assert_eq!(shift.total_revenue, Some(Money::from_sum(1_250_000)));
        assert_eq!(shift.cancelled_count, None);
        assert_eq!(shift.peak_hour.as_deref(), Some("13:00-14:00"));
    }

    #[test]
    fn unknown_roles_do_not_break_login() {
        let json = r#"{"token": "t", "user": {"id": 1, "role": "SUPERVISOR", "permissions": ["order.pay"]}, "active_shift": null}"#;
        let l: Login = serde_json::from_str(json).unwrap();
        assert_eq!(l.user.role, Role::Other);
        assert!(l.user.can("order.pay"));
        assert!(!l.user.can("order.cancel"));
    }
}
