//! The till's HTTP API (the local Alpha POS backend on the LAN), as plain
//! blocking calls. Call it from worker threads, never from the UI thread.
//! Contract: docs/research/till-api-map.md.
//!
//! On the main till the same crate also talks to the till server's control
//! API (`control`, Settings → Server) and finds the main till on the network
//! (`discovery`, for terminals).

pub mod control;
pub mod discovery;
pub mod live;

use std::sync::RwLock;
use std::time::Duration;

use alpha_pos_core::model::*;
use alpha_pos_core::{Money, time};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// The till answered and said no; `message` is meant for the cashier.
    #[error("{message}")]
    Refused { status: u16, message: String, code: Option<String>, errors: Option<Value>, details: Option<Value> },
    /// The session ended (expired, logged out elsewhere, another client).
    #[error("{0}")]
    LoggedOut(String),
    /// The licence kill switch: every business call is refused until it is active.
    #[error("{message}")]
    Licence { code: String, message: String },
    /// No answer: the till PC is off, the cable is out, or the address is wrong.
    #[error("cannot reach the till ({0})")]
    Network(String),
    #[error("unexpected answer from the till: {0}")]
    Decode(String),
}

impl ApiError {
    pub fn code(&self) -> Option<&str> {
        match self {
            ApiError::Refused { code, .. } => code.as_deref(),
            ApiError::Licence { code, .. } => Some(code),
            _ => None,
        }
    }
    pub fn status(&self) -> Option<u16> {
        match self {
            ApiError::Refused { status, .. } => Some(*status),
            ApiError::LoggedOut(_) => Some(401),
            ApiError::Licence { .. } => Some(503),
            _ => None,
        }
    }
    /// The till has no such route at all (an older till server): its
    /// catch-all answers 404 with the status "Not Found" and no message.
    pub fn is_missing_route(&self) -> bool {
        matches!(self, ApiError::Refused { status: 404, message, .. } if message == "Not Found")
    }

    pub fn is_network(&self) -> bool {
        matches!(self, ApiError::Network(_))
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

/// An item for a new order.
#[derive(Debug, Clone, Serialize)]
pub struct NewItem {
    pub product_id: i64,
    pub quantity: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct NewCustomer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NewOrder {
    pub items: Vec<NewItem>,
    pub order_type: OrderType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub customer: Option<NewCustomer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_address: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Created {
    pub order_id: i64,
    pub display_id: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tender {
    pub method: String,
    pub amount: Money,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Paid {
    pub is_paid: bool,
    pub order_id: i64,
    pub payment_action_id: Option<String>,
    pub paid_at: Option<String>,
    pub payment_method: Option<String>,
    pub total_amount: Option<Money>,
    pub discount_amount: Option<Money>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct DiscountApplied {
    pub order_discount_id: Option<i64>,
    pub discount_code: Option<String>,
    pub discount_amount: Option<Money>,
    pub order_total: Option<Money>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct GiftAdded {
    pub item_id: Option<i64>,
    pub already_added: bool,
    pub gift: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PerkAdded {
    pub item_id: Option<i64>,
    pub price: Option<Money>,
    pub list_price: Option<Money>,
    pub saving: Option<Money>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LicenceStatus {
    pub status: String,
    pub is_blocked: bool,
    pub message: Option<String>,
    pub days_remaining: Option<i64>,
    pub warn: Option<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct OrderQuery {
    pub statuses: Vec<&'static str>,
    pub payment_status: Option<&'static str>,
    /// Orders this cashier took.
    pub cashier_id: Option<i64>,
    pub page: i64,
    pub per_page: i64,
}

/// One till connection. The session is bound to this client's User-Agent,
/// so every call must go through the same `Till`.
pub struct Till {
    base: String,
    agent: ureq::Agent,
    token: RwLock<Option<String>>,
}

const SLOW: Duration = Duration::from_secs(12);
/// Closing a shift that ran for weeks takes a weak till PC well over SLOW.
const CLOSE_WAIT: Duration = Duration::from_secs(120);

impl Till {
    /// `base` like "http://192.168.1.20:8000"; `device` names this PC in the
    /// User-Agent so the till's session list says which till is which.
    pub fn new(base: &str, device: &str) -> Till {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(format!("AlphaPOS/{} ({device})", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(SLOW))
            .build()
            .into();
        Till { base: base.trim_end_matches('/').to_string(), agent, token: RwLock::new(None) }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn set_token(&self, token: Option<String>) {
        *self.token.write().unwrap() = token;
    }

    pub fn has_token(&self) -> bool {
        self.token.read().unwrap().is_some()
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn auth<B>(&self, req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match self.token.read().unwrap().as_deref() {
            Some(t) => req.header("Authorization", format!("Bearer {t}")),
            None => req,
        }
    }

    fn finish<T: DeserializeOwned>(&self, resp: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<T> {
        let mut resp = resp.map_err(|e| ApiError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().map_err(|e| ApiError::Network(e.to_string()))?;
        decode(status, &text)
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        noted("GET", path, self.finish(self.auth(self.agent.get(&self.url(path))).call()))
    }

    fn get_quick<T: DeserializeOwned>(&self, path: &str, wait: Duration) -> Result<T> {
        let req = self.agent.get(&self.url(path)).config().timeout_global(Some(wait)).build();
        noted("GET", path, self.finish(self.auth(req).call()))
    }

    fn send<T: DeserializeOwned>(&self, method: &str, path: &str, body: &Value, key: Option<&str>) -> Result<T> {
        noted(method, path, self.send_now(method, path, body, key))
    }

    fn send_now<T: DeserializeOwned>(&self, method: &str, path: &str, body: &Value, key: Option<&str>) -> Result<T> {
        let url = self.url(path);
        let req = match method {
            "POST" => self.agent.post(&url),
            "PATCH" => self.agent.patch(&url),
            "PUT" => self.agent.put(&url),
            "DELETE" => {
                let req = self.auth(self.agent.delete(&url));
                return self.finish(req.call());
            }
            _ => unreachable!("method {method}"),
        };
        let mut req = self.auth(req);
        if let Some(k) = key {
            req = req.header("Idempotency-Key", k);
        }
        self.finish(req.send_json(body))
    }

    // --- connection and login -------------------------------------------------

    /// `GET /healthz`: plain text "ok desktop-1.0.47". Not licence-gated.
    pub fn health(&self) -> Result<String> {
        noted("GET", "/healthz", self.health_now())
    }

    fn health_now(&self) -> Result<String> {
        let req = self.agent.get(&self.url("/healthz")).config().timeout_global(Some(Duration::from_secs(3))).build();
        let mut resp = req.call().map_err(|e| ApiError::Network(e.to_string()))?;
        let text = resp.body_mut().read_to_string().map_err(|e| ApiError::Network(e.to_string()))?;
        if resp.status().is_success() && text.starts_with("ok") {
            Ok(text.trim().to_string())
        } else {
            Err(ApiError::Decode(format!("not an Alpha POS till: {}", text.chars().take(60).collect::<String>())))
        }
    }

    pub fn licence(&self) -> Result<LicenceStatus> {
        self.get_quick("/api/licensing/status", Duration::from_secs(4))
    }

    pub fn staff(&self) -> Result<Vec<Staff>> {
        #[derive(Deserialize)]
        struct D {
            cashiers: Vec<Staff>,
        }
        Ok(self.get::<D>("/cashiers")?.cashiers)
    }

    /// The PIN goes as a string: a number would lose leading zeros (the old
    /// client's "PIN 0123 never works" bug). Login opens or resumes the shift.
    pub fn login(&self, user_id: i64, pin: &str) -> Result<Login> {
        let login: Login = self.send("POST", "/auth-login", &json!({"user_id": user_id, "password": pin}), None)?;
        self.set_token(Some(login.token.clone()));
        Ok(login)
    }

    /// Ends the session only; the shift stays open until it is closed.
    pub fn logout(&self) -> Result<()> {
        let r: Result<Value> = self.send("POST", "/auth-logout", &json!({}), None);
        self.set_token(None);
        r.map(|_| ())
    }

    // --- menu ---------------------------------------------------------------

    pub fn categories(&self) -> Result<Vec<Category>> {
        #[derive(Deserialize)]
        struct D {
            categories: Vec<Category>,
        }
        Ok(self.get::<D>("/categories/active")?.categories)
    }

    /// Every product, all pages (best sellers of the last 30 days first).
    pub fn products(&self) -> Result<Vec<Product>> {
        #[derive(Deserialize)]
        struct D {
            products: Vec<Product>,
            #[serde(default)]
            pagination: Pagination,
        }
        let mut all = Vec::new();
        for page in 1..=50 {
            let d: D = self.get(&format!("/products?per_page=100&page={page}"))?;
            all.extend(d.products);
            if !d.pagination.has_next {
                break;
            }
        }
        Ok(all)
    }

    pub fn payment_methods(&self) -> Result<Vec<PaymentMethod>> {
        #[derive(Deserialize)]
        struct D {
            methods: Vec<PaymentMethod>,
        }
        Ok(self.get::<D>("/payment-methods")?.methods)
    }

    // --- orders -------------------------------------------------------------

    pub fn orders(&self, q: &OrderQuery) -> Result<(Vec<Order>, Pagination)> {
        #[derive(Deserialize)]
        struct D {
            orders: Vec<Order>,
            #[serde(default)]
            pagination: Pagination,
        }
        let mut path = format!("/orders?page={}&per_page={}", q.page.max(1), q.per_page.clamp(1, 100));
        if !q.statuses.is_empty() {
            path.push_str(&format!("&statuses={}", q.statuses.join(",")));
        }
        if let Some(p) = q.payment_status {
            path.push_str(&format!("&payment_status={p}"));
        }
        if let Some(c) = q.cashier_id {
            path.push_str(&format!("&cashier_id={c}"));
        }
        // Newest first (the till's default too, said out loud).
        path.push_str("&order_by=-created_at");
        let d: D = self.get(&path)?;
        Ok((d.orders, d.pagination))
    }

    pub fn order(&self, id: i64) -> Result<Order> {
        #[derive(Deserialize)]
        struct D {
            order: Order,
        }
        Ok(self.get::<D>(&format!("/orders/{id}"))?.order)
    }

    /// `key` makes a retry safe: send the same key again after a timeout.
    pub fn create_order(&self, order: &NewOrder, key: &str) -> Result<Created> {
        let body = serde_json::to_value(order).map_err(|e| ApiError::Decode(e.to_string()))?;
        self.send("POST", "/orders/create", &body, Some(key))
    }

    pub fn add_item(&self, order: i64, product: i64, quantity: i64) -> Result<()> {
        self.send::<Value>("POST", &format!("/orders/{order}/add-item"), &json!({"product_id": product, "quantity": quantity}), Some(&new_key())).map(|_| ())
    }

    pub fn set_quantity(&self, order: i64, item: i64, quantity: i64) -> Result<()> {
        self.send::<Value>("PATCH", &format!("/orders/{order}/items/{item}"), &json!({"quantity": quantity}), None).map(|_| ())
    }

    /// Removing the last line deletes the whole (unpaid) order.
    pub fn remove_item(&self, order: i64, item: i64) -> Result<()> {
        self.send::<Value>("DELETE", &format!("/orders/{order}/items/{item}/remove"), &json!({}), None).map(|_| ())
    }

    pub fn set_phone(&self, order: i64, phone: &str) -> Result<()> {
        self.send::<Value>("PATCH", &format!("/orders/{order}/details"), &json!({"phone_number": phone}), None).map(|_| ())
    }

    pub fn set_note(&self, order: i64, note: &str) -> Result<()> {
        self.send::<Value>("PATCH", &format!("/orders/{order}/details"), &json!({"order_note": note}), None).map(|_| ())
    }

    pub fn set_address(&self, order: i64, address: &str) -> Result<()> {
        self.send::<Value>("PATCH", &format!("/orders/{order}/details"), &json!({"delivery_address": address}), None).map(|_| ())
    }

    pub fn set_type(&self, order: i64, order_type: OrderType) -> Result<()> {
        self.send::<Value>("PATCH", &format!("/orders/{order}/type"), &json!({"order_type": order_type}), None).map(|_| ())
    }

    pub fn set_status(&self, order: i64, status: &str) -> Result<()> {
        self.send::<Value>("PATCH", &format!("/orders/{order}/status"), &json!({"status": status}), None).map(|_| ())
    }

    /// Pays an order. Retrying with the same `key` never charges twice.
    pub fn pay(&self, order: i64, tenders: &[Tender], discount_pct: Option<&str>, key: &str) -> Result<Paid> {
        let mut body = json!({"payments": tenders});
        if let Some(main) = dominant(tenders) {
            body["payment_method"] = json!(main);
        }
        if let Some(p) = discount_pct {
            body["discount_percent"] = json!(p);
        }
        self.send("POST", &format!("/orders/{order}/pay"), &body, Some(key))
    }

    /// A zero total (or a 100 % discount) is settled with a method and no
    /// tender lines.
    pub fn pay_zero(&self, order: i64, method: &str, discount_pct: Option<&str>, key: &str) -> Result<Paid> {
        let mut body = json!({"payments": [], "payment_method": method});
        if let Some(p) = discount_pct {
            body["discount_percent"] = json!(p);
        }
        self.send("POST", &format!("/orders/{order}/pay"), &body, Some(key))
    }

    /// Voids an unpaid order; on a paid one this records a refund.
    pub fn cancel(&self, order: i64, reason: &str, key: &str) -> Result<()> {
        self.send::<Value>("POST", &format!("/orders/{order}/cancel"), &json!({"reason": reason}), Some(key)).map(|_| ())
    }

    pub fn apply_discount(&self, order: i64, code: &str) -> Result<DiscountApplied> {
        self.send("POST", &format!("/orders/{order}/apply-discount"), &json!({"code": code}), Some(&new_key()))
    }

    /// Needs the id from `apply_discount` (the old client sent `{}`, the
    /// server kept the discount and the drawer went wrong).
    pub fn remove_discount(&self, order: i64, order_discount_id: i64) -> Result<()> {
        self.send::<Value>("POST", &format!("/orders/{order}/remove-discount"), &json!({"order_discount_id": order_discount_id}), Some(&new_key())).map(|_| ())
    }

    pub fn secret_word(&self, order: i64, word: &str) -> Result<DiscountApplied> {
        self.send("POST", &format!("/orders/{order}/check-secret-word"), &json!({"word": word}), None)
    }

    // --- Smart Coin ---------------------------------------------------------
    //
    // A cafe without Smart Coin (`set_smart_coin(false)`) never asks: these
    // answer at once, as a till server without the routes would.

    /// Member by QR code or phone. Never fails because the cloud is down:
    /// then `online` is false and `coins` is empty.
    pub fn member_by_code(&self, code: &str) -> Result<MemberLookup> {
        smart_coin_on()?;
        self.get_quick(&format!("/coins/member?code={}", enc(code)), Duration::from_secs(5))
    }

    pub fn member_by_phone(&self, phone: &str) -> Result<MemberLookup> {
        smart_coin_on()?;
        self.get_quick(&format!("/coins/member?phone={}", enc(phone)), Duration::from_secs(5))
    }

    pub fn add_gift(&self, order: i64, code: &str) -> Result<GiftAdded> {
        smart_coin_on()?;
        self.send("POST", &format!("/orders/{order}/gift"), &json!({"code": code}), None)
    }

    /// After the gift's line was removed: give the gift back to the member.
    pub fn release_gift(&self, order: i64, code: &str) -> Result<()> {
        smart_coin_on()?;
        self.send::<Value>("POST", &format!("/orders/{order}/gift/release"), &json!({"code": code}), None).map(|_| ())
    }

    pub fn add_perk(&self, order: i64, perk: &str, product: i64) -> Result<PerkAdded> {
        smart_coin_on()?;
        self.send("POST", &format!("/orders/{order}/perk"), &json!({"perk": perk, "product_id": product}), None)
    }

    // --- shift and drawer ---------------------------------------------------

    pub fn current_shift(&self) -> Result<Option<Shift>> {
        self.get("/shifts/current")
    }

    /// The orders a shift took (by its cashier, created since `from`), newest
    /// first, page by page until they are older than the shift. `paid`
    /// picks paid or unpaid ones; cancelled orders never come back. A day is
    /// a few pages; a shift left open for weeks (Şehir's before the new till)
    /// can be 20 000 orders, and its Z report needs all of them.
    pub fn shift_orders(&self, cashier: Option<i64>, from: i64, paid: bool) -> Result<Vec<Order>> {
        let mut all = Vec::new();
        for page in 1..=300 {
            let q = OrderQuery { payment_status: Some(if paid { "PAID" } else { "UNPAID" }), cashier_id: cashier, page, per_page: 100, ..Default::default() };
            let (orders, pg) = self.orders(&q)?;
            let older = orders.last().and_then(|o| o.created_at.as_deref()).and_then(time::parse).is_some_and(|t| t < from);
            all.extend(orders);
            if older || !pg.has_next {
                break;
            }
        }
        Ok(all)
    }

    /// The cashier's own close with a blind count per tender.
    pub fn end_shift(&self, counted: &[(String, Money)], notes: &str) -> Result<Shift> {
        let counted: serde_json::Map<String, Value> = counted.iter().map(|(m, a)| (m.clone(), json!(a.to_wire()))).collect();
        let req = self.agent.post(&self.url("/shifts/end")).config().timeout_global(Some(CLOSE_WAIT)).build();
        noted("POST", "/shifts/end", self.finish(self.auth(req).send_json(&json!({"counted": counted, "notes": notes}))))
    }

    pub fn expenses(&self, shift: i64) -> Result<Vec<Expense>> {
        self.get(&format!("/api/cashbox/shifts/{shift}/expenses/"))
    }

    /// Pays money out of the drawer; a supplier recipient also lowers that
    /// supplier's balance on the till.
    pub fn add_expense(&self, shift: i64, amount: Money, category: Option<i64>, comment: &str, to: Option<Recipient>) -> Result<Value> {
        let mut body = json!({"amount": amount.to_wire(), "comment": comment});
        if let Some(c) = category {
            body["category_id"] = json!(c);
        }
        match to {
            Some(Recipient::User(id)) => body["recipient_user_id"] = json!(id),
            Some(Recipient::Supplier(id)) => body["recipient_supplier_id"] = json!(id),
            None => {}
        }
        self.send("POST", &format!("/api/cashbox/shifts/{shift}/expenses/"), &body, None)
    }

    /// Staff and suppliers matching `q` (15 of each).
    pub fn expense_recipients(&self, q: &str) -> Result<Recipients> {
        self.get(&format!("/api/cashbox/recipients/search/?q={}", enc(q)))
    }

    pub fn expense_categories(&self) -> Result<Vec<ExpenseCategory>> {
        self.get("/api/cashbox/categories/")
    }

    /// A new expense category (managers and admins only).
    pub fn add_expense_category(&self, name: &str) -> Result<ExpenseCategory> {
        self.send("POST", "/api/cashbox/categories/", &json!({"name": name}), None)
    }

    // --- couriers -------------------------------------------------------------

    pub fn couriers(&self) -> Result<Vec<Courier>> {
        self.get("/api/couriers/")
    }

    /// Dispatches `order` with a courier, or clears it (`None`).
    pub fn assign_courier(&self, order: i64, courier: Option<i64>, address: Option<&str>) -> Result<()> {
        let mut body = json!({"order_id": order, "courier_id": courier});
        if let Some(a) = address.filter(|a| !a.trim().is_empty()) {
            body["addr_text"] = json!(a.trim());
        }
        self.send::<Value>("POST", "/api/couriers/assign", &body, None).map(|_| ())
    }

    // --- kitchen, customer display, printing ---------------------------------

    /// The kitchen queue. Needs an ADMIN, MANAGER or CASHIER session (the
    /// till refuses CHEF sessions on this route).
    pub fn chef_display(&self) -> Result<Vec<ChefOrder>> {
        #[derive(Deserialize)]
        struct D {
            #[serde(default)]
            orders: Vec<ChefOrder>,
        }
        Ok(self.get::<D>("/orders/chef-display")?.orders)
    }

    /// Order numbers being prepared and ready (the hall board).
    pub fn client_display(&self) -> Result<QueueBoard> {
        self.get("/orders/client-display")
    }

    pub fn item_ready(&self, order: i64, item: i64, ready: bool) -> Result<Value> {
        let verb = if ready { "ready" } else { "unready" };
        self.send("POST", &format!("/orders/{order}/items/{item}/{verb}"), &json!({}), None)
    }

    pub fn order_ready(&self, order: i64) -> Result<Value> {
        self.send("POST", &format!("/orders/{order}/ready"), &json!({}), None)
    }

    pub fn claim_print_job(&self) -> Result<Value> {
        self.send("POST", "/orders/print-jobs/claim", &json!({}), None)
    }

    pub fn ack_print_job(&self, token: &str) -> Result<Value> {
        self.send("POST", &format!("/orders/print-jobs/{token}/ack"), &json!({}), None)
    }

    pub fn fail_print_job(&self, token: &str, error: &str) -> Result<Value> {
        self.send("POST", &format!("/orders/print-jobs/{token}/fail"), &json!({"error": error}), None)
    }

    // --- customers ----------------------------------------------------------

    pub fn find_clients(&self, q: &str) -> Result<Value> {
        self.get(&format!("/clients?q={}", enc(q)))
    }

    /// A customer's history by phone; None when the till does not know them.
    pub fn client_by_phone(&self, phone: &str) -> Result<Option<ClientHistory>> {
        match self.get(&format!("/clients/lookup?phone={}", enc(phone))) {
            Ok(h) => Ok(Some(h)),
            Err(ApiError::Refused { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// A software update, as described by the manifest at the update address.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct UpdateManifest {
    pub version: String,
    /// Where the installer is.
    pub url: String,
    /// The installer's SHA-256, in hex: checked before anything runs.
    pub sha256: String,
    pub notes: String,
}

/// Reads an update manifest (plain JSON, not the till's envelope).
pub fn update_manifest(url: &str) -> Result<UpdateManifest> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).build().into();
    let mut resp = agent.get(url).call().map_err(|e| ApiError::Network(e.to_string()))?;
    let text = resp.body_mut().read_to_string().map_err(|e| ApiError::Network(e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| ApiError::Decode(e.to_string()))
}

/// Downloads `url` into `path`, telling `progress` (bytes so far, total).
pub fn download(url: &str, path: &std::path::Path, progress: &dyn Fn(u64, Option<u64>)) -> Result<()> {
    use std::io::{Read, Write};
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(600))).build().into();
    let mut resp = agent.get(url).call().map_err(|e| ApiError::Network(e.to_string()))?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let mut body = resp.body_mut().with_config().limit(512 * 1024 * 1024).reader();
    let mut file = std::fs::File::create(path).map_err(|e| ApiError::Network(e.to_string()))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| ApiError::Network(e.to_string()))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| ApiError::Network(e.to_string()))?;
        done += n as u64;
        progress(done, total);
    }
    file.sync_all().map_err(|e| ApiError::Network(e.to_string()))
}

/// Fetches a small file (a map tile) whole. Tile servers ask every client to
/// say who it is, hence the User-Agent.
pub fn fetch_bytes(url: &str, timeout: Duration) -> Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(format!("AlphaPOS/{} (restaurant till; delivery map)", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut resp = agent.get(url).call().map_err(|e| ApiError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(ApiError::Network(format!("HTTP {}", resp.status().as_u16())));
    }
    resp.body_mut().with_config().limit(4 * 1024 * 1024).read_to_vec().map_err(|e| ApiError::Network(e.to_string()))
}

/// Fetches a file of at most `limit` bytes whole (a brand pack that comes
/// with an install code).
pub fn fetch_file(url: &str, timeout: Duration, limit: u64) -> Result<Vec<u8>> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(timeout)).user_agent(format!("AlphaPOS-Kassa/{}", env!("CARGO_PKG_VERSION"))).build().into();
    let mut resp = agent.get(url).call().map_err(|e| ApiError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(ApiError::Network(format!("HTTP {}", resp.status().as_u16())));
    }
    resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| ApiError::Network(e.to_string()))
}

static SMART_COIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether this cafe runs Smart Coin. Off, the Smart Coin calls never reach
/// the till (a till server without them, like Şehir Cafe's 1.0.47, would only
/// answer 404).
pub fn set_smart_coin(on: bool) {
    SMART_COIN.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn smart_coin_on() -> Result<()> {
    if SMART_COIN.load(std::sync::atomic::Ordering::Relaxed) {
        Ok(())
    } else {
        Err(ApiError::Refused { status: 404, message: "Not Found".into(), code: Some("smart_coin_off".into()), errors: None, details: None })
    }
}

/// A fresh idempotency key for one logical action. Keep it for retries.
pub fn new_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The payment's main method, worked out as the till checks it (it refuses a
/// `payment_method` that differs): the totals per method in the order they
/// first appear, and the first of equal totals wins (half by card, half in
/// cash names the card when the card came first).
fn dominant(tenders: &[Tender]) -> Option<&str> {
    let mut totals: Vec<(&str, Money)> = Vec::new();
    for t in tenders {
        match totals.iter_mut().find(|(method, _)| *method == t.method) {
            Some((_, sum)) => *sum += t.amount,
            None => totals.push((t.method.as_str(), t.amount)),
        }
    }
    let mut best: Option<(&str, Money)> = None;
    for (method, sum) in totals {
        if best.is_none_or(|(_, top)| sum > top) {
            best = Some((method, sum));
        }
    }
    best.map(|(method, _)| method)
}

fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Reads the till's envelope `{success, message, data}` or its error shapes.
/// Writes a failed request to the log. The path goes without its query, so
/// no phone number or search ends up in the log.
fn noted<T>(method: &str, path: &str, result: Result<T>) -> Result<T> {
    if let Err(e) = &result {
        let path = path.split('?').next().unwrap_or(path);
        match e {
            ApiError::Refused { status, .. } => log::info!("{method} {path}: refused ({status}): {e}"),
            ApiError::LoggedOut(_) => log::info!("{method} {path}: the session ended: {e}"),
            ApiError::Licence { code, .. } => log::warn!("{method} {path}: licence ({code}): {e}"),
            ApiError::Network(_) | ApiError::Decode(_) => log::warn!("{method} {path}: {e}"),
        }
    }
    result
}

pub fn decode<T: DeserializeOwned>(status: u16, text: &str) -> Result<T> {
    let v: Value = serde_json::from_str(text).map_err(|_| ApiError::Decode(format!("HTTP {status}: {}", text.chars().take(120).collect::<String>())))?;
    let message = v
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str))
        .or_else(|| v.get("status").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let code = v.get("code").and_then(Value::as_str).map(str::to_string);
    if status == 401 {
        return Err(ApiError::LoggedOut(message));
    }
    if status == 503 && code.as_deref().is_some_and(|c| c.starts_with("license_")) {
        return Err(ApiError::Licence { code: code.unwrap_or_default(), message });
    }
    let ok = (200..300).contains(&status) && v.get("success").and_then(Value::as_bool).unwrap_or(true);
    if !ok {
        return Err(ApiError::Refused {
            status,
            message: if message.is_empty() { format!("HTTP {status}") } else { message },
            code,
            errors: v.get("errors").cloned(),
            details: v.get("details").cloned(),
        });
    }
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    serde_json::from_value(data).map_err(|e| ApiError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_route_is_told_from_a_missing_member() {
        let route = decode::<Value>(404, r#"{"status": "Not Found", "status_code": 404, "success": false, "data": "<!DOCTYPE html>"}"#).unwrap_err();
        assert!(route.is_missing_route());
        let member = decode::<Value>(404, r#"{"success": false, "message": "Member not found"}"#).unwrap_err();
        assert!(!member.is_missing_route());
    }

    #[test]
    fn reads_success_and_refusals() {
        let ok: Value = decode(200, r#"{"success": true, "message": "ok", "data": {"a": 1}}"#).unwrap();
        assert_eq!(ok["a"], 1);
        let none: Option<Shift> = decode(200, r#"{"success": true, "message": "No shift", "data": null}"#).unwrap();
        assert!(none.is_none());
        let refused =
            decode::<Value>(409, r#"{"success": false, "message": "Sovgʻa ishlatilgan", "code": "GIFT_USED", "details": {"order_uuid": "x"}}"#).unwrap_err();
        assert_eq!(refused.code(), Some("GIFT_USED"));
        assert_eq!(refused.to_string(), "Sovgʻa ishlatilgan");
        assert!(matches!(decode::<Value>(401, r#"{"success": false, "message": "Invalid or expired session"}"#), Err(ApiError::LoggedOut(_))));
        assert!(matches!(
            decode::<Value>(503, r#"{"success": false, "code": "license_expired", "message": "Litsenziya tugadi"}"#),
            Err(ApiError::Licence { .. })
        ));
        // Framework 404s come wrapped differently.
        let e = decode::<Value>(404, r#"{"status": "Not Found", "status_code": 404, "success": false, "data": "<html>"}"#).unwrap_err();
        assert_eq!(e.status(), Some(404));
    }

    #[test]
    fn the_biggest_tender_names_the_payment() {
        let t = [Tender { method: "CASH".into(), amount: Money::from_sum(20_000) }, Tender { method: "UZCARD".into(), amount: Money::from_sum(48_000) }];
        assert_eq!(dominant(&t), Some("UZCARD"));
        assert_eq!(serde_json::to_value(&t[0]).unwrap(), json!({"method": "CASH", "amount": "20000.00"}));
        // Half and half: the first one names it, as the till decides.
        let half = |a: &str, b: &str| [Tender { method: a.into(), amount: Money::from_sum(50_000) }, Tender { method: b.into(), amount: Money::from_sum(50_000) }];
        assert_eq!(dominant(&half("UZCARD", "CASH")), Some("UZCARD"));
        assert_eq!(dominant(&half("CASH", "UZCARD")), Some("CASH"));
        // Two guests in cash outweigh one card bigger than each of them.
        let split = [
            Tender { method: "CASH".into(), amount: Money::from_sum(30_000) },
            Tender { method: "UZCARD".into(), amount: Money::from_sum(50_000) },
            Tender { method: "CASH".into(), amount: Money::from_sum(30_000) },
        ];
        assert_eq!(dominant(&split), Some("CASH"));
        assert_eq!(dominant(&[]), None);
    }

    #[test]
    fn encodes_query_values() {
        assert_eq!(enc("+998 90"), "%2B998%2090");
        assert_eq!(enc("SC14622033711"), "SC14622033711");
    }
}
