//! Whose till this is: its name, logo, colours, place and features.
//!
//! Two sources, the second winning over the first:
//!
//! 1. The build's brand kit, chosen at build time (one installer per cafe):
//!
//!      tools/build-installer.sh                              Smart Food (the default)
//!      ALPHA_POS_BRAND_KIT=shehir tools/build-installer.sh   Şehir Cafe
//!      ALPHA_POS_BRAND_KIT=sultan tools/build-installer.sh   Sultan Tandir
//!
//!    A kit's screens are ui/brand/<kit>.slint (build.rs gives that file to
//!    the UI as `@brand`), its pictures assets/brand/<kit>/, its colours
//!    `theme::palette`. Finer switches on top of a kit, at build time:
//!    - `ALPHA_POS_BRAND`: the cafe's name on a fresh install;
//!    - `ALPHA_POS_UPDATE_URL`: that cafe's update manifest; empty = no
//!      updates (build.rs refuses Smart Food's channel in another kit);
//!    - `ALPHA_POS_SMART_COIN=off`: Smart Food's kit without Smart Coin.
//!
//! 2. A brand pack (docs/BRANDING.md, the contract in BRAND_PACK.md): data,
//!    made in the control center's Brand Studio or by hand, that dresses any
//!    build as any restaurant with no compiling. Looked for, in this order:
//!    `--brand-pack <folder or .alphabrand>`, `ALPHA_POS_BRAND_PACK`, then the
//!    pack the setup installed in the settings folder (`brand/`; never for
//!    `--snapshot` and `--drive`, which only take the first two). Every key
//!    and picture is checked at start-up: a bad one falls back on its own
//!    (a bad wordmark: the mark and the name), and every problem is logged.
//!    Nothing found, or a pack that cannot be read at all: the kit, exactly
//!    as before.
//!
//! The brand also carries its place: the clock, the money, the phones and
//! the language of a fresh install. Sultan Tandir is in Istanbul (UTC+3,
//! Turkish lira with kuruş, +90 phones, Turkish, cash and card only); the
//! other kits are in Uzbekistan (UTC+5, so'm, +998, Uzbek, the till server's
//! own methods); a pack says where it is (`region`).

mod dress;
mod pack;
mod picture;
mod region;
mod zip;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use alpha_pos_core::Money;
use alpha_pos_core::model::PaymentMethod;
use alpha_pos_core::money;
use alpha_pos_core::tender::CASH;
use alpha_pos_core::time;
use serde::{Deserialize, Serialize};
use slint::SharedString;

pub use dress::{dress_app, dress_display};
pub use picture::Picture;
pub use region::Region;

use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kit {
    SmartFood,
    Shehir,
    Sultan,
}

/// The kit this build was made with (build.rs checked the name).
pub const KIT: Kit = match env!("ALPHA_POS_KIT").as_bytes() {
    b"shehir" => Kit::Shehir,
    b"sultan" => Kit::Sultan,
    _ => Kit::SmartFood,
};

/// The card method's code at Sultan Tandir (the till server counts it with
/// the cards).
pub const CARD: &str = "CARD";

/// The payment codes a brand pack may fix (the till server's tender set).
pub const TENDERS: [&str; 6] = [CASH, CARD, "HUMO", "UZCARD", "PAYME", "CLICK"];

// --- The kit's own values (build time) ------------------------------------------

mod kit {
    use super::{KIT, Kit};

    /// The cafe's name on a fresh install.
    pub const NAME: &str = match option_env!("ALPHA_POS_BRAND") {
        Some(name) => name,
        None => match KIT {
            Kit::Shehir => "Şehir Cafe",
            Kit::Sultan => "Sultan Tandir",
            Kit::SmartFood => "Smart Food",
        },
    };

    /// Where this cafe's updates are announced; empty = updates off.
    pub const UPDATE_URL: &str = match option_env!("ALPHA_POS_UPDATE_URL") {
        Some(url) => url,
        None => match KIT {
            // Şehir Cafe has no update channel yet: a new version is installed by hand.
            Kit::Shehir => "",
            // Sultan Tandir (Istanbul) has none either.
            Kit::Sultan => "",
            Kit::SmartFood => "https://pos.smartfood.work/alpha-pos/updates/manifest.json",
        },
    };

    /// Whether this cafe runs Smart Coin (members, coins, gifts, perks).
    pub const LOYALTY: bool = matches!(env!("ALPHA_POS_LOYALTY").as_bytes(), b"on");

    /// Who hears the recorded voice (`notifier.wav`, "your order is ready"):
    /// Şehir's customers, when a number turns ready on the hall board, while
    /// the kitchen gets a bell of its own. Smart Food keeps the voice as the
    /// kitchen's new-order sound and a chime on the board; so does Sultan
    /// Tandir (the voice is Uzbek, the cafe is in Istanbul).
    pub const READY_VOICE: bool = matches!(KIT, Kit::Shehir);

    /// The receipt logo built into this kit (1-bit, 576 dots across).
    pub const RECEIPT_LOGO: &[u8] = include_bytes!(env!("ALPHA_POS_RECEIPT_LOGO"));

    /// The last lines of a fresh receipt: the old till's wording at Smart Food
    /// (with their feedback phone). Şehir Cafe's logo already carries its
    /// tagline, so its receipt ends with the thanks; Sultan Tandir's
    /// customers in Istanbul read it in Turkish.
    pub const THANKS: &str = match KIT {
        Kit::Sultan => "TEŞEKKÜR EDERİZ!",
        Kit::Shehir | Kit::SmartFood => "XARIDINGIZ UCHUN RAHMAT!",
    };
    pub const FOOTER: &str = match KIT {
        Kit::Shehir | Kit::Sultan => "",
        Kit::SmartFood => "FIKR BILDIRISH UCHUN TEL: +998 90 205 50 80",
    };

    /// The look of a fresh install: Şehir Cafe and Sultan Tandir start in their
    /// light look (kept under the old "saffron" key), Smart Food in Day.
    pub const LOOK: &str = match KIT {
        Kit::Shehir | Kit::Sultan => "saffron",
        Kit::SmartFood => "day",
    };

    /// A pack made from this kit (tools/kit-to-pack.py) keeps this id.
    pub const ID: &str = match KIT {
        Kit::Shehir => "shehir-cafe",
        Kit::Sultan => "sultan-tandir",
        Kit::SmartFood => "smart-food",
    };
}

// --- The brand in use ---------------------------------------------------------

/// Everything that makes the till this restaurant's, from the kit or a pack.
#[derive(Debug)]
pub struct Brand {
    /// The pack in use; None: the build's kit.
    pub pack: Option<PackInfo>,
    pub name: String,
    pub tagline: String,
    /// A small "by Alpha POS" line on the sign-in, About and the gate.
    pub powered_by: bool,
    /// The pack's colours (the looks are derived from them); None: the kit's
    /// own looks.
    pub colors: Option<Colors>,
    /// The look of a fresh install ("day", "night", "saffron", "auto").
    pub look: String,
    pub region: Region,
    /// The payment methods this cafe takes whatever the till server lists
    /// (code, label); None: the till server's own list.
    pub methods: Option<Vec<(String, String)>>,
    pub receipt_title: String,
    pub receipt_thanks: String,
    pub receipt_footer: String,
    /// The receipt logo as PNG bytes (empty: none, the title prints instead).
    pub receipt_logo: Vec<u8>,
    pub smart_coin: bool,
    pub ready_voice: bool,
    pub update_url: String,
    pub art: Art,
    /// What was wrong with the pack, for the log.
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PackInfo {
    pub id: String,
    pub version: u32,
    /// Where it was read from (the log, Settings → About).
    pub path: String,
}

/// A pack's colours, checked: 0xRRGGBB each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    /// Buttons, active states, prices, the splash.
    pub primary: u32,
    /// Text on the primary (readable: 4.5:1 or black/white).
    pub on_primary: u32,
    /// Highlights: a second brand colour, or the primary again.
    pub accent: u32,
    /// The light background tint.
    pub paper: u32,
}

impl Colors {
    /// The brand has a second colour of its own (Şehir's gold on green).
    pub fn two_tone(&self) -> bool {
        self.accent != self.primary
    }
}

/// A pack's pictures, decoded and sized for the screens.
#[derive(Clone, Debug, Default)]
pub struct Art {
    /// The square mark, at most 640 px, and a small one for small places.
    pub mark: Option<Picture>,
    pub mark_small: Option<Picture>,
    /// How the mark reads on a ground: mostly dark (it needs a light ground)
    /// or mostly light (it needs a dark one); a mark with its own ground
    /// (opaque, or a badge) is neither.
    pub mark_dark: bool,
    pub mark_light: bool,
    /// The mark's own colour (its colourful part), if it has one.
    pub dominant: Option<u32>,
    /// Horizontal logos for light and for dark grounds.
    pub wordmark: Option<Picture>,
    pub wordmark_dark: Option<Picture>,
    /// Full-screen splash art (16:9).
    pub splash: Option<Picture>,
}

static BRAND: OnceLock<Brand> = OnceLock::new();
static LOGGED: AtomicBool = AtomicBool::new(false);

/// The brand in use (the kit's until `apply` read a pack).
pub fn get() -> &'static Brand {
    BRAND.get_or_init(Brand::kit)
}

/// Finds the brand (a pack, else the kit) and puts the whole process in its
/// place: its clock and money for the screens, receipts, reports and the
/// log. First thing at start-up, before any other thread runs. The pack's
/// problems are logged by `dress_app`, once the log is open.
pub fn apply() {
    let args: Vec<String> = std::env::args().collect();
    let b = BRAND.get_or_init(|| load(&args));
    time::set_utc_offset(b.region.utc_offset);
    time::set_zone_name(&b.region.zone);
    money::set_currency(b.region.currency);
}

/// Where the setup puts a restaurant's pack (and the till after an install
/// code): `%APPDATA%\AlphaPOS-Kassa\brand\`, `$XDG_CONFIG_HOME/alpha-pos/brand/`.
pub fn installed_dir() -> PathBuf {
    crate::config::dir().join("brand")
}

fn load(args: &[String]) -> Brand {
    let harness = args.iter().any(|a| a == "--snapshot" || a == "--drive");
    let arg = args.iter().position(|a| a == "--brand-pack").and_then(|i| args.get(i + 1)).cloned();
    let env = std::env::var("ALPHA_POS_BRAND_PACK").ok().filter(|v| !v.trim().is_empty());
    let chosen = match arg.or(env) {
        Some(v) if matches!(v.trim(), "none" | "kit" | "off") => None,
        Some(v) => Some(PathBuf::from(v.trim())),
        // An installed pack, for the real till only: a test run renders what it is told.
        None if !harness => Some(installed_dir()).filter(|d| pack::present(d)),
        None => None,
    };
    let Some(path) = chosen else {
        return Brand::kit();
    };
    match pack::open(&path) {
        Ok(p) => Brand::from_pack(p),
        Err(e) => {
            let mut b = Brand::kit();
            b.problems.push(format!("brand pack {}: {e}; the built-in brand ({}) is used", path.display(), kit::NAME));
            b
        }
    }
}

impl Brand {
    /// The build's kit, exactly as it always was.
    pub fn kit() -> Brand {
        Brand {
            pack: None,
            name: kit::NAME.into(),
            tagline: String::new(),
            powered_by: true,
            colors: None,
            look: kit::LOOK.into(),
            region: Region::of_kit(KIT),
            methods: match KIT {
                // Sultan Tandir takes cash ("Nakit") and card ("Kart") only.
                Kit::Sultan => Some(vec![(CASH.into(), String::new()), (CARD.into(), String::new())]),
                Kit::Shehir | Kit::SmartFood => None,
            },
            receipt_title: kit::NAME.into(),
            receipt_thanks: kit::THANKS.into(),
            receipt_footer: kit::FOOTER.into(),
            receipt_logo: kit::RECEIPT_LOGO.to_vec(),
            smart_coin: kit::LOYALTY,
            ready_voice: kit::READY_VOICE,
            update_url: kit::UPDATE_URL.into(),
            art: Art::default(),
            problems: Vec::new(),
        }
    }

    /// A checked pack, every missing or bad item already replaced.
    fn from_pack(p: pack::Pack) -> Brand {
        let spec = p.spec;
        let look = match spec.look.as_str() {
            "dark" => "night",
            "auto" => "auto",
            _ => "day",
        };
        Brand {
            pack: Some(PackInfo { id: spec.id, version: spec.version, path: p.path }),
            receipt_title: spec.receipt_title.unwrap_or_else(|| spec.name.clone()),
            receipt_thanks: spec.receipt_thanks.unwrap_or_else(|| region::thanks(&spec.region.language).into()),
            receipt_footer: spec.receipt_footer.unwrap_or_default(),
            name: spec.name,
            tagline: spec.tagline,
            powered_by: spec.powered_by,
            colors: Some(spec.colors),
            look: look.into(),
            region: spec.region,
            methods: spec.methods,
            receipt_logo: p.receipt_logo,
            smart_coin: spec.smart_coin,
            ready_voice: spec.ready_voice,
            update_url: spec.update_url,
            art: p.art,
            problems: p.problems,
        }
    }

    /// "Sultan Tandir (pack sultan-tandir v3, /path)" or "Smart Food (built in)".
    pub fn describe(&self) -> String {
        match &self.pack {
            Some(p) => format!("{} (brand pack {} v{}, {})", self.name, p.id, p.version, p.path),
            None => format!("{} (built in)", self.name),
        }
    }
}

/// Logs the pack in use and its problems, once (the log is open by now).
fn log_once() {
    if LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    let b = get();
    if b.pack.is_some() {
        log::info!("brand: {}", b.describe());
    }
    for problem in &b.problems {
        log::warn!("{problem}");
    }
}

// --- What the rest of the till asks -------------------------------------------

/// The cafe's name on a fresh install (the top bar, the sign-in, the receipt
/// title, the customer display); a manager can change it in Settings → Receipt.
pub fn name() -> &'static str {
    &get().name
}

/// The pack in use (None: the build's kit).
pub fn pack() -> Option<&'static PackInfo> {
    get().pack.as_ref()
}

/// The pack's colours (None: the kit's own looks).
pub fn colors() -> Option<Colors> {
    get().colors
}

/// Where this cafe's updates are announced; empty = updates off. Never one
/// cafe's tills on another cafe's channel: its releases carry the other
/// cafe's name.
pub fn update_url() -> &'static str {
    &get().update_url
}

/// Whether this cafe runs Smart Coin (members, coins, gifts, perks). Without
/// it the till never shows any of it and never asks the till server for it.
pub fn smart_coin() -> bool {
    get().smart_coin
}

/// Whether the hall board plays the recorded "order ready" voice (the kitchen
/// then gets a bell of its own), or keeps it as the kitchen's sound.
pub fn ready_voice() -> bool {
    get().ready_voice
}

/// The receipt logo (PNG; empty: none). A cafe's own logo.png in the
/// settings folder replaces it.
pub fn receipt_logo() -> &'static [u8] {
    &get().receipt_logo
}

/// Whose logo the built-in receipt logo is, for Settings → Receipt.
pub fn receipt_logo_owner() -> &'static str {
    match (&get().pack, KIT) {
        (Some(_), _) => name(),
        (None, Kit::Shehir) => "Şehir Cafe",
        (None, Kit::Sultan) => "Sultan Tandir",
        (None, Kit::SmartFood) => "Smart Food",
    }
}

/// The last lines of a fresh receipt.
pub fn receipt_thanks() -> &'static str {
    &get().receipt_thanks
}

pub fn receipt_footer() -> &'static str {
    &get().receipt_footer
}

/// The receipt's title on a fresh install (the cafe's name).
pub fn receipt_title() -> &'static str {
    &get().receipt_title
}

/// The language of a fresh install ("uz", "ru", "en", "tr"); settings
/// already there keep theirs.
pub fn language() -> &'static str {
    &get().region.language
}

/// The on-screen keyboard of a fresh install (ui/components/keyboard.slint:
/// 0 Oʻzbek, 1 Русский, 2 Ўзбек, 3 English, 4 Türkçe).
pub fn keyboard_layout() -> i32 {
    get().region.keyboard
}

/// The look of a fresh install.
pub fn look() -> &'static str {
    &get().look
}

/// The word after an amount on the screens and receipts: so'm in the
/// cashier's language in Uzbekistan, the pack's symbol elsewhere ("TL").
pub fn currency() -> SharedString {
    let r = &get().region;
    if r.own_word { tr("soʻm", "сум", "sum") } else { r.currency.word.into() }
}

/// An amount with the money's word, before or after it as the money writes
/// it ("125 000 soʻm", "7,50 TL", "$7,50").
pub fn with_currency(amount: &str) -> String {
    money::place_word(amount, &currency(), get().region.currency.before)
}

/// Whether hundredths are real money here (lira with kuruş), or so'm read whole.
pub fn cents() -> bool {
    get().region.currency.cents
}

/// An amount as the shift's totals read it: whole so'm (an average carries
/// tiyin nobody pays), but lira with their kuruş.
pub fn shown(m: Money) -> Money {
    if cents() { m } else { m.whole() }
}

/// The round notes quick cash offers above a bill, in whole units: so'm
/// (5 000 to 200 000), Turkish notes (5 to 200 TL), a pack's money.
pub fn cash_steps() -> &'static [i64] {
    &get().region.cash_steps
}

/// A cash count this close to what the till expects is right (the coins
/// nobody counts): 1 000 so'm, or one lira.
pub fn cash_slack() -> Money {
    get().region.cash_slack
}

/// The payment methods this cafe takes, in order, whatever the till server
/// lists (Sultan Tandir: cash "Nakit" and card "Kart"; a pack's fixed
/// methods), named in the cashier's language. `None`: the till server's own
/// list.
pub fn payment_methods() -> Option<Vec<PaymentMethod>> {
    let own = get().methods.as_ref()?;
    Some(
        own.iter()
            .enumerate()
            .map(|(i, (code, label))| PaymentMethod {
                code: code.clone(),
                label: if region::usual_name(code, label) { usual_label(code) } else { label.clone() },
                color: None,
                sort_order: i as i64,
                is_active: true,
            })
            .collect(),
    )
}

/// A method's usual name in the cashier's language.
fn usual_label(code: &str) -> String {
    match code {
        CASH => tr("Naqd", "Наличные", "Cash").to_string(),
        CARD => tr("Karta", "Карта", "Card").to_string(),
        "UZCARD" => "Uzcard".into(),
        "HUMO" => "Humo".into(),
        "PAYME" => "Payme".into(),
        other => other.to_string(),
    }
}

/// A payment method's name on the screens and receipts: this cafe's own
/// (in the cashier's language), else the till server's label; a code the
/// list lacks (an old order paid another way) still reads as its usual name.
pub fn method_name(code: &str, methods: &[PaymentMethod]) -> String {
    let own = payment_methods();
    let list = own.as_deref().unwrap_or(methods);
    list.iter().find(|m| m.code == code).map(|m| m.label.clone()).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| usual_label(code))
}

/// Whether the shift's totals and reports have a Payme line (Uzbekistan, or
/// a pack whose fixed methods include it).
pub fn payme() -> bool {
    let b = get();
    match (&b.pack, &b.methods) {
        (Some(_), Some(methods)) => methods.iter().any(|(code, _)| code == "PAYME"),
        (Some(_), None) => b.region.country == "UZ",
        (None, _) => KIT != Kit::Sultan,
    }
}

/// Where the delivery map opens: the restaurant's town, and how close.
pub fn map_home() -> ((f64, f64), i32) {
    let r = &get().region;
    (r.map, r.map_zoom)
}

/// Whose restaurant this is, for what a pack has no key for (the demo
/// screens' menu, a bakery's menu icons): a pack made from a built-in kit
/// (tools/kit-to-pack.py keeps the kit's id) is that cafe's; any other pack
/// is nobody's in particular.
pub fn flavour() -> Option<Kit> {
    match pack() {
        None => Some(KIT),
        Some(p) => match p.id.as_str() {
            "smart-food" => Some(Kit::SmartFood),
            "shehir-cafe" => Some(Kit::Shehir),
            "sultan-tandir" => Some(Kit::Sultan),
            _ => None,
        },
    }
}

/// The third look is a light frame (Şehir Cafe's and Sultan Tandir's kits,
/// whose Day frame is their colour); elsewhere a charcoal one.
pub fn light_third_look() -> bool {
    pack().is_none() && KIT != Kit::SmartFood
}

// --- Settings that came from another brand --------------------------------------

/// The brand defaults a settings file was given, so that a later brand (an
/// install code that brought a pack, a new version of the pack, a PC moved
/// to another cafe) can tell what nobody changed since.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// "smart-food", "demo-kafe": the kit's or the pack's id.
    pub id: String,
    pub version: u32,
    pub title: String,
    pub thanks: String,
    pub footer: String,
    pub update_url: String,
    pub look: String,
    pub language: String,
    pub keyboard_layout: i32,
}

/// The defaults the brand in use gives a fresh install.
pub fn record() -> Record {
    let b = get();
    let (id, version) = b.pack.as_ref().map_or((kit::ID.to_string(), 0), |p| (p.id.clone(), p.version));
    Record {
        id,
        version,
        title: b.receipt_title.clone(),
        thanks: b.receipt_thanks.clone(),
        footer: b.receipt_footer.clone(),
        update_url: b.update_url.clone(),
        look: b.look.clone(),
        language: b.region.language.clone(),
        keyboard_layout: b.region.keyboard,
    }
}

/// The build's kit's defaults (what a settings file from before brand packs
/// was given).
fn kit_record() -> Record {
    let k = Brand::kit();
    Record {
        id: kit::ID.into(),
        version: 0,
        title: k.receipt_title,
        thanks: k.receipt_thanks,
        footer: k.receipt_footer,
        update_url: k.update_url,
        look: k.look,
        language: k.region.language,
        keyboard_layout: k.region.keyboard,
    }
}

/// Brings loaded settings to the brand in use: another cafe's leftovers go
/// (`clean_foreign`), and when the brand changed since the file was written,
/// every default nobody changed takes the new brand's (the receipt texts, the
/// update channel, the look, the language and keyboard). What staff chose
/// stays.
pub fn adopt(s: &mut crate::config::Settings) {
    clean_foreign(s);
    move_to(s, kit_record(), record());
}

/// Moves settings from the brand they were given (`kit`'s, for a file from
/// before brand packs) to `now`'s.
fn move_to(s: &mut crate::config::Settings, kit: Record, now: Record) {
    let was = if s.brand.id.is_empty() { kit } else { s.brand.clone() };
    if was.id != now.id || was.version != now.version {
        let mut changed: Vec<&str> = Vec::new();
        let mut take = |field: &mut String, was: &str, now: &str, what: &'static str| {
            if field == was && was != now {
                *field = now.to_string();
                changed.push(what);
            }
        };
        take(&mut s.receipt.title, &was.title, &now.title, "receipt title");
        take(&mut s.receipt.thanks, &was.thanks, &now.thanks, "receipt thanks");
        take(&mut s.receipt.footer, &was.footer, &now.footer, "receipt footer");
        take(&mut s.update_url, &was.update_url, &now.update_url, "update channel");
        take(&mut s.look, &was.look, &now.look, "look");
        take(&mut s.language, &was.language, &now.language, "language");
        if s.keyboard_layout == was.keyboard_layout && was.keyboard_layout != now.keyboard_layout {
            s.keyboard_layout = now.keyboard_layout;
            changed.push("keyboard");
        }
        if !changed.is_empty() {
            log::info!("the brand changed from {} v{} to {} v{}: the {} follow it", was.id, was.version, now.id, now.version, changed.join(", "));
        }
    }
    s.brand = now;
}

/// Settings written by another cafe's build (a PC moved between cafes, a
/// test install) must not carry that cafe into this one: its name on the
/// receipts, its update channel, its feedback phone or its bot's QR.
pub fn clean_foreign(s: &mut crate::config::Settings) {
    let own = flavour();
    if own == Some(Kit::SmartFood) {
        return;
    }
    let pack = pack().is_some();
    let coins = smart_coin();
    let foreign = |text: &str| {
        let t = text.to_lowercase();
        let smart_food = t.contains("smartfood") || t.contains("smart food") || t.contains("205 50 80") || (!coins && t.contains("smart coin"));
        // Şehir Cafe's, in any other cafe's build.
        let shehir = own != Some(Kit::Shehir) && (t.contains("şehir") || t.contains("shehir") || t.contains("sehir cafe"));
        // Sultan Tandir's, under any other cafe's pack.
        let sultan = pack && own != Some(Kit::Sultan) && t.contains("sultan tandir");
        smart_food || shehir || sultan
    };
    if foreign(&s.update_url) {
        log::warn!("settings carried another cafe's update channel: cleared");
        s.update_url = update_url().into();
    }
    if foreign(&s.receipt.title) {
        s.receipt.title = receipt_title().into();
    }
    if foreign(&s.receipt.footer) {
        s.receipt.footer = receipt_footer().into();
    }
    if foreign(&s.receipt.thanks) {
        s.receipt.thanks = receipt_thanks().into();
    }
    if foreign(&s.receipt.lines) {
        s.receipt.lines.clear();
    }
    if foreign(&s.receipt.qr_data) || foreign(&s.receipt.qr_caption) {
        s.receipt.qr = false;
        s.receipt.qr_data.clear();
        s.receipt.qr_caption.clear();
    }
}

/// Reads and checks a pack without using it: the brand it makes and what
/// was wrong.
#[cfg(test)]
pub fn inspect(path: &Path) -> Result<Brand, String> {
    pack::open(path).map(Brand::from_pack)
}

/// Puts a pack (a .alphabrand archive, as an install code brings it,
/// ONE_APP.md) where the till looks for it, once it is known to read; the
/// till wears it from its next start. The pack there before is kept as
/// `brand.old`, and a half-written folder never replaces a whole one.
#[allow(dead_code)] // the install-code flow calls it
pub fn install(archive: &[u8]) -> Result<PackInfo, String> {
    install_into(archive, &installed_dir())
}

fn install_into(archive: &[u8], dir: &Path) -> Result<PackInfo, String> {
    let files = pack::archive_files(archive)?;
    let brand = Brand::from_pack(pack::check(files.clone(), "from the install code")?);
    let parent = dir.parent().ok_or("no settings folder")?.to_path_buf();
    let fresh = parent.join("brand.new");
    let old = parent.join("brand.old");
    let write = || -> std::io::Result<()> {
        let _ = std::fs::remove_dir_all(&fresh);
        std::fs::create_dir_all(&fresh)?;
        for (name, bytes) in &files {
            std::fs::write(fresh.join(name), bytes)?;
        }
        let _ = std::fs::remove_dir_all(&old);
        if dir.exists() {
            std::fs::rename(&dir, &old)?;
        }
        std::fs::rename(&fresh, &dir)
    };
    write().map_err(|e| format!("the brand pack could not be written to {} ({e})", dir.display()))?;
    let info = brand.pack.clone().ok_or("no pack")?;
    log::info!("brand pack {} v{} installed in {} ({} problems): used from the next start", info.id, info.version, dir.display(), brand.problems.len());
    for problem in &brand.problems {
        log::warn!("{problem}");
    }
    Ok(PackInfo { path: dir.display().to_string(), ..info })
}

#[cfg(test)]
mod tests;
