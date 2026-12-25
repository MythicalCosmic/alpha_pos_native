//! Per-PC settings: which till to talk to, this PC's name and its look.
//! Saved as JSON next to the user's app data:
//!   Windows: %APPDATA%\AlphaPOS-Kassa\settings.json
//!   Linux:   $XDG_CONFIG_HOME/alpha-pos/settings.json

use std::path::PathBuf;

use alpha_pos_core::model::OrderType;
use alpha_pos_print::{Connection, Printer, Profile};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The till backend, "http://192.168.1.20:8000".
    pub server: String,
    /// "main": this PC runs the till server (the till starts and watches it,
    /// address http://127.0.0.1:8000); "terminal": another PC does; "": not
    /// chosen yet (the first-run wizard asks).
    pub server_role: String,
    /// A random id for this PC, sent in the User-Agent.
    pub device_id: String,
    /// "day", "night", "saffron" or "auto" (night after 19:00).
    pub look: String,
    /// The owner's accent colour, "#RRGGBB"; empty = the look's own.
    pub accent: String,
    /// "uz", "ru", "en" or "tr".
    pub language: String,
    pub pin_length: u32,
    pub photo_tiles: bool,
    /// 0 = fit the screen.
    pub columns: u32,
    pub density: f32,
    pub font_scale: f32,
    /// 0 turns animations off (weak PCs); 1 is normal.
    pub motion: f32,
    /// Hide dishes that cost 0 (the Smart Coin gift products).
    pub hide_free_products: bool,
    /// Kitchen board columns the chef picked (3–6); 0 = by screen width.
    pub kitchen_cols: u8,
    /// "HALL", "PICKUP" or "DELIVERY": what a new ticket starts as.
    pub default_order_type: String,
    /// What this PC is: "till" (cashier) or "kitchen" (kitchen screen).
    pub role: String,
    /// The look the till had before this PC became a kitchen screen (the
    /// kitchen starts dark; back to a till, that look comes back).
    pub till_look: String,
    /// The second monitor: "off", "mirror" (the customer sees the ticket)
    /// or "queue" (order numbers being prepared / ready).
    pub customer_display: String,
    /// A friendly name for this PC ("Kassa 1"), shown to the till.
    pub device_name: String,
    /// The printers this PC prints on, and what each one is for.
    pub printers: Vec<PrinterSetup>,
    /// When things print by themselves.
    pub print_rules: PrintRules,
    /// What the customer receipt says.
    pub receipt: ReceiptDesign,
    /// The operator phone link (calls from the cafe's phones).
    pub operator: bool,
    /// The on-screen keyboard for touch tills.
    pub keyboard: bool,
    /// The on-screen keyboard's last layout (0 Uzbek Latin, 1 Russian,
    /// 2 Uzbek Cyrillic, 3 English).
    pub keyboard_layout: i32,
    /// Where new versions are announced (an update manifest URL); empty =
    /// no automatic updates.
    pub update_url: String,
    /// The owner's names for dine in, takeaway, delivery (empty = default).
    pub order_labels: Vec<String>,
    /// How the screen is drawn: "auto" (GPU, falling back to software) or
    /// "software" (always works, for old graphics drivers).
    pub renderer: String,
    /// The owner's Telegram sales reports (run on one PC only).
    pub telegram: TelegramSettings,
    /// Chimes: a new online order, a new kitchen order, an order ready.
    pub sounds: bool,
    /// Each sound on its own: a new Telegram / QR order at the till, a new
    /// order in the kitchen, a ready number on the hall board.
    pub sound_online: bool,
    pub sound_kitchen: bool,
    pub sound_ready: bool,
    /// 0 low, 1 medium, 2 high.
    pub sound_volume: u8,
    /// Who may give discounts on this PC.
    pub discounts: DiscountPolicy,
    /// The cash amounts offered on the pay sheet (so'm); empty: the next
    /// round notes.
    pub quick_cash: Vec<i64>,
    /// An ordinary window instead of the full-screen till.
    pub windowed: bool,
    /// How dishes look on the menu: "card" (white, the default), "soft" or "solid".
    pub tile_style: String,
    /// Operator phones were set up here at least once (at the first start
    /// the setting is taken over from Smart POS's pairing file).
    pub operator_decided: bool,
    /// The brand whose defaults this file was given (crates/app/src/brand.rs,
    /// `adopt`); a file from before brand packs has none.
    #[serde(default)]
    pub brand: crate::brand::Record,
}

/// Who may give discounts on this PC, as Smart POS: managers always,
/// cashiers only when it is allowed here, after the PIN.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscountPolicy {
    pub cashier_allowed: bool,
    /// SHA-256 of the salt and the PIN. The PIN itself is never stored
    /// (Smart POS kept it in plain text). Four digits are no secret from
    /// someone who can read this file; this only keeps it off the screen.
    pub pin_hash: String,
    pub pin_salt: String,
}

impl DiscountPolicy {
    pub fn set_pin(&mut self, pin: &str) {
        self.pin_salt = uuid_like()[..16].to_string();
        self.pin_hash = pin_hash(&self.pin_salt, pin);
    }

    pub fn has_pin(&self) -> bool {
        !self.pin_hash.is_empty()
    }

    pub fn check(&self, pin: &str) -> bool {
        self.has_pin() && pin_hash(&self.pin_salt, pin) == self.pin_hash
    }
}

fn pin_hash(salt: &str, pin: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("alpha-pos-discount:{salt}:{pin}")).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramSettings {
    /// The bot's token from @BotFather; empty = reports off.
    pub token: String,
    pub owner_chat: i64,
    pub owner_user: i64,
    pub owner_name: String,
    pub daily: bool,
    pub daily_time: String,
    pub last_daily: String,
}

impl Default for TelegramSettings {
    fn default() -> Self {
        TelegramSettings {
            token: String::new(),
            owner_chat: 0,
            owner_user: 0,
            owner_name: String::new(),
            daily: true,
            daily_time: "03:10".into(),
            last_daily: String::new(),
        }
    }
}

/// One printer and its jobs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrinterSetup {
    pub id: String,
    pub name: String,
    pub printer: Printer,
    /// Customer receipts, bills and shift reports.
    pub receipts: bool,
    /// Kitchen tickets.
    pub kitchen: bool,
    /// Kitchen tickets only for these categories (empty = every dish).
    pub categories: Vec<i64>,
    pub copies: u8,
    /// The cash drawer is plugged into this printer.
    pub drawer: bool,
}

impl Default for PrinterSetup {
    fn default() -> Self {
        PrinterSetup {
            id: uuid_like()[..12].to_string(),
            name: String::new(),
            printer: Printer::new(Connection::Network { host: String::new(), port: 9100 }, Profile::default()),
            receipts: true,
            kitchen: false,
            categories: Vec::new(),
            copies: 1,
            drawer: false,
        }
    }
}

/// When the customer's receipt (or bill) prints by itself, per order type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReceiptWhen {
    /// When the order is sent: the bill goes with the bag (takeaway, delivery).
    Sent,
    /// Only when the cashier taps Print.
    Never,
    /// After payment (dine in). Also what a value from a newer version reads as.
    #[serde(other)]
    Paid,
}

impl ReceiptWhen {
    pub const ALL: [ReceiptWhen; 3] = [ReceiptWhen::Sent, ReceiptWhen::Paid, ReceiptWhen::Never];
}

/// As Smart POS: dine in after payment, takeaway and delivery when sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReceiptRules {
    pub hall: ReceiptWhen,
    pub pickup: ReceiptWhen,
    pub delivery: ReceiptWhen,
}

impl Default for ReceiptRules {
    fn default() -> Self {
        ReceiptRules { hall: ReceiptWhen::Paid, pickup: ReceiptWhen::Sent, delivery: ReceiptWhen::Sent }
    }
}

impl ReceiptRules {
    pub fn get(&self, kind: OrderType) -> ReceiptWhen {
        match kind {
            OrderType::Hall => self.hall,
            OrderType::Pickup => self.pickup,
            OrderType::Delivery => self.delivery,
        }
    }

    pub fn set(&mut self, kind: OrderType, when: ReceiptWhen) {
        match kind {
            OrderType::Hall => self.hall = when,
            OrderType::Pickup => self.pickup = when,
            OrderType::Delivery => self.delivery = when,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintRules {
    /// When the customer receipt prints by itself, per order type. Orders of
    /// only ready products (drinks) never print by themselves.
    pub receipt: ReceiptRules,
    /// A kitchen ticket when an order goes to the kitchen.
    pub kitchen_on_send: bool,
    /// Print the online (Telegram) orders the till queues for this PC.
    pub online_orders: bool,
    /// Open the cash drawer when cash is taken.
    pub drawer_on_cash: bool,
    /// Print the Z report when a shift is closed.
    pub shift_report_on_close: bool,
}

impl Default for PrintRules {
    fn default() -> Self {
        PrintRules { receipt: ReceiptRules::default(), kitchen_on_send: true, online_orders: true, drawer_on_cash: true, shift_report_on_close: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReceiptDesign {
    pub title: String,
    /// Address, phone: one per line.
    pub lines: String,
    /// Print `logo.png` from the settings folder at the top.
    pub logo: bool,
    pub thanks: String,
    pub footer: String,
    pub qr: bool,
    pub qr_data: String,
    pub qr_caption: String,
    /// "Smart Coin: coins in the Telegram app" for members.
    pub coin_line: bool,
    /// The order number in very large type at the bottom.
    pub big_number: bool,
    /// Text size: 0.85 small … 1.25 large.
    pub scale: f32,
}

impl Default for ReceiptDesign {
    fn default() -> Self {
        ReceiptDesign {
            title: crate::brand::receipt_title().into(),
            lines: String::new(),
            logo: true,
            // The old till's receipt wording (Smart POS, the cafe's settings).
            thanks: crate::brand::receipt_thanks().into(),
            footer: crate::brand::receipt_footer().into(),
            qr: false,
            qr_data: String::new(),
            qr_caption: String::new(),
            coin_line: true,
            big_number: true,
            scale: 1.0,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            server: "http://127.0.0.1:8000".into(),
            server_role: String::new(),
            device_id: random_id(),
            // The brand's look of a fresh install (Şehir Cafe and Sultan Tandir
            // start in their light look, kept under the "saffron" key).
            look: crate::brand::look().into(),
            accent: String::new(),
            // The cafe's language (Turkish in Istanbul, Uzbek elsewhere).
            language: crate::brand::language().into(),
            pin_length: 4,
            photo_tiles: false,
            columns: 0,
            density: 1.0,
            font_scale: 1.0,
            motion: 1.0,
            hide_free_products: true,
            kitchen_cols: 0,
            default_order_type: "HALL".into(),
            role: "till".into(),
            till_look: String::new(),
            customer_display: "off".into(),
            device_name: String::new(),
            printers: Vec::new(),
            print_rules: PrintRules::default(),
            receipt: ReceiptDesign::default(),
            operator: false,
            keyboard: true,
            keyboard_layout: crate::brand::keyboard_layout(),
            // This cafe's update channel (a manifest on its cloud server).
            update_url: crate::brand::update_url().into(),
            order_labels: Vec::new(),
            renderer: "auto".into(),
            telegram: TelegramSettings::default(),
            sounds: true,
            sound_online: true,
            sound_kitchen: true,
            sound_ready: true,
            sound_volume: 1,
            discounts: DiscountPolicy::default(),
            quick_cash: Vec::new(),
            windowed: false,
            tile_style: "card".into(),
            operator_decided: false,
            brand: crate::brand::record(),
        }
    }
}

fn random_id() -> String {
    uuid_like()
}

/// Whether the JSON object in `bytes` has `key` at its top level.
fn has_key(bytes: &[u8], key: &str) -> bool {
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).is_ok_and(|v| v.get(key).is_some())
}

/// "main" for an address on this PC, else "terminal".
pub fn role_of(server: &str) -> &'static str {
    let host = server.split("://").nth(1).unwrap_or(server).split(['/', ':']).next().unwrap_or("");
    if host == "localhost" || host.starts_with("127.") || host == "[" || host.is_empty() { "main" } else { "terminal" }
}

pub(crate) fn uuid_like() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// Where settings.json lives (shown in Settings → About).
pub fn path() -> PathBuf {
    dir().join("settings.json")
}

pub fn dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("AlphaPOS-Kassa");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("alpha-pos");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("alpha-pos")
}

impl Settings {
    pub fn load() -> Settings {
        let path = dir().join("settings.json");
        let mut s = match std::fs::read(&path) {
            Ok(bytes) => {
                let (mut s, intact) = Settings::parse(&bytes);
                // Settings from before the main till / terminal choice: an
                // address on this PC is a main till, any other a terminal
                // (an existing till never sees the first-run wizard).
                if s.server_role.is_empty() && !has_key(&bytes, "server_role") {
                    s.server_role = role_of(&s.server).into();
                }
                if !intact {
                    // Keep what was there before anything is written over it.
                    let keep = path.with_extension(format!("json.bak-{}", alpha_pos_core::time::now()));
                    match std::fs::copy(&path, &keep) {
                        Ok(_) => log::error!("settings.json was partly unreadable: the readable parts are kept, the file as it was is in {}", keep.display()),
                        Err(e) => log::error!("settings.json was partly unreadable and could not be copied aside: {e}"),
                    }
                }
                s
            }
            Err(_) => Settings::default(),
        };
        // Receipts that still carry this app's first wording get the old
        // till's (the cafe's own), as the owner asked; edited ones stay.
        if s.receipt.thanks == "Rahmat! Yana kutib qolamiz." && s.receipt.footer.trim().is_empty() {
            s.receipt.thanks = crate::brand::receipt_thanks().into();
            s.receipt.footer = crate::brand::receipt_footer().into();
        }
        // Another cafe's leftovers go; a new brand's defaults replace the old
        // brand's where nobody changed them.
        crate::brand::adopt(&mut s);
        if let Ok(server) = std::env::var("ALPHA_POS_SERVER") {
            s.server = server;
            if s.server_role.is_empty() {
                s.server_role = role_of(&s.server).into();
            }
        }
        // Development: ALPHA_POS_ROLE=main|terminal|ask ("ask" shows the wizard).
        match std::env::var("ALPHA_POS_ROLE").as_deref() {
            Ok(r @ ("main" | "terminal")) => s.server_role = r.into(),
            Ok("ask") => s.server_role.clear(),
            _ => {}
        }
        if s.device_id.is_empty() {
            s.device_id = random_id();
        }
        s.save();
        s
    }

    /// Reads settings.json as kindly as possible: a byte-order mark (a
    /// Notepad edit) is skipped, and a field this version cannot read (a
    /// value from a newer version, a typo) falls back to its default while
    /// every other field is kept. The flag says whether it all read.
    pub fn parse(bytes: &[u8]) -> (Settings, bool) {
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_start_matches('\u{feff}');
        if let Ok(s) = serde_json::from_str::<Settings>(text) {
            return (s, true);
        }
        let Ok(serde_json::Value::Object(fields)) = serde_json::from_str::<serde_json::Value>(text) else {
            return (Settings::default(), false);
        };
        let Ok(mut merged) = serde_json::to_value(Settings::default()) else {
            return (Settings::default(), false);
        };
        for (key, value) in fields {
            let mut candidate = merged.clone();
            candidate[key.as_str()] = value;
            if serde_json::from_value::<Settings>(candidate.clone()).is_ok() {
                merged = candidate;
            } else {
                log::warn!("settings.json: the field \"{key}\" could not be read and keeps its default");
            }
        }
        (serde_json::from_value(merged).unwrap_or_default(), false)
    }

    /// Writes the settings safely: to a new file, flushed to the disk, then
    /// moved over the old one, so a power cut never leaves half a file.
    pub fn save(&self) -> bool {
        let dir = dir();
        let result = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
            let tmp = dir.join("settings.json.tmp");
            {
                use std::io::Write;
                let mut f = std::fs::File::create(&tmp)?;
                f.write_all(text.as_bytes())?;
                f.sync_all()?;
            }
            std::fs::rename(&tmp, dir.join("settings.json"))
        })();
        if let Err(e) = &result {
            log::error!("settings could not be saved: {e}");
        }
        result.is_ok()
    }

    /// This PC runs the till server (a main till).
    pub fn is_main(&self) -> bool {
        self.server_role == "main"
    }

    /// "192.168.1.20" or "192.168.1.20:8000" or a full URL -> a full URL.
    pub fn normalize_server(raw: &str) -> Option<String> {
        let raw = raw.trim().trim_end_matches('/');
        if raw.is_empty() || raw.contains(' ') {
            return None;
        }
        let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") { raw.to_string() } else { format!("http://{raw}") };
        let host_part = with_scheme.split("://").nth(1)?;
        Some(if host_part.contains(':') { with_scheme } else { format!("{with_scheme}:8000") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_settings_file_keeps_what_it_can() {
        let good = Settings { server: "http://192.168.1.20:8000".into(), device_name: "Kassa 1".into(), ..Settings::default() };
        let text = serde_json::to_string(&good).unwrap();
        // A byte-order mark from Notepad.
        let (s, intact) = Settings::parse(format!("\u{feff}{text}").as_bytes());
        assert!(intact && s.server == good.server);
        // A field this version cannot read keeps its default; the rest stays.
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["printers"] = serde_json::json!("not a list");
        v["print_rules"]["receipt"]["hall"] = serde_json::json!("someday");
        let (s, intact) = Settings::parse(v.to_string().as_bytes());
        assert!(!intact);
        assert_eq!(s.server, good.server);
        assert_eq!(s.device_name, "Kassa 1");
        assert!(s.printers.is_empty());
        assert_eq!(s.print_rules.receipt.hall, ReceiptWhen::Paid, "an unknown choice reads as after payment");
        // Not JSON at all: defaults.
        let (s, intact) = Settings::parse(b"\x00\x00garbage");
        assert!(!intact && s.server == Settings::default().server);
    }

    #[test]
    fn the_discount_pin_is_kept_as_a_salted_hash() {
        let mut d = DiscountPolicy::default();
        assert!(!d.check("1234"), "no PIN set: nothing unlocks");
        d.set_pin("1234");
        assert!(d.check("1234") && !d.check("4321") && !d.check(""));
        assert!(!d.pin_hash.contains("1234") && d.pin_hash.len() == 64);
        let first = d.pin_hash.clone();
        d.set_pin("1234");
        assert_ne!(first, d.pin_hash, "a new salt each time");
    }

    #[test]
    fn a_fresh_install_speaks_the_cafes_language_and_old_settings_keep_theirs() {
        let fresh = Settings::default();
        assert_eq!(fresh.language, crate::brand::language());
        assert_eq!(fresh.keyboard_layout, crate::brand::keyboard_layout());
        if crate::brand::KIT == crate::brand::Kit::Sultan {
            assert_eq!((fresh.language.as_str(), fresh.keyboard_layout), ("tr", 4), "Türkçe and the Turkish Q keyboard");
        } else {
            assert_eq!((fresh.language.as_str(), fresh.keyboard_layout), ("uz", 0));
        }
        // Settings written before keep the language and keyboard chosen then.
        let mut old = serde_json::to_value(Settings::default()).unwrap();
        old["language"] = serde_json::json!("ru");
        old["keyboard_layout"] = serde_json::json!(1);
        let (s, intact) = Settings::parse(old.to_string().as_bytes());
        assert!(intact);
        assert_eq!((s.language.as_str(), s.keyboard_layout), ("ru", 1));
    }

    #[test]
    fn older_settings_get_a_role_from_their_address() {
        assert_eq!(role_of("http://127.0.0.1:8000"), "main");
        assert_eq!(role_of("http://localhost:8000"), "main");
        assert_eq!(role_of("http://192.168.1.20:8000"), "terminal");
        assert_eq!(role_of("192.168.1.20"), "terminal");
        let old = serde_json::json!({"server": "http://192.168.1.20:8000", "device_id": "x"}).to_string();
        assert!(!has_key(old.as_bytes(), "server_role"));
        let (s, _) = Settings::parse(old.as_bytes());
        assert_eq!(s.server_role, "", "parsing alone leaves it to load()");
        let fresh = serde_json::to_string(&Settings::default()).unwrap();
        assert!(has_key(fresh.as_bytes(), "server_role"), "a new file says it was asked");
        assert_eq!(Settings::default().server_role, "", "a fresh install asks");
    }

    #[test]
    fn server_addresses_are_completed() {
        assert_eq!(Settings::normalize_server("192.168.1.20").as_deref(), Some("http://192.168.1.20:8000"));
        assert_eq!(Settings::normalize_server("192.168.1.20:9000/").as_deref(), Some("http://192.168.1.20:9000"));
        assert_eq!(Settings::normalize_server("http://till.local:8000").as_deref(), Some("http://till.local:8000"));
        assert_eq!(Settings::normalize_server(" ").as_deref(), None);
    }
}
