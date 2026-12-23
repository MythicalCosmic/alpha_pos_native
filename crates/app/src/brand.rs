//! Which cafe this build is for. One installer per cafe, chosen at build
//! time by its brand kit:
//!
//!   tools/build-installer.sh                              Smart Food (the default)
//!   ALPHA_POS_BRAND_KIT=shehir tools/build-installer.sh   Şehir Cafe
//!   ALPHA_POS_BRAND_KIT=sultan tools/build-installer.sh   Sultan Tandir
//!
//! A kit is everything that makes the till that cafe's: its name, logo (the
//! screens, the splash, the receipts, the installer), colours and looks, its
//! update channel and whether it runs Smart Coin. Its screens are
//! ui/brand/<kit>.slint (build.rs gives that file to the UI as `@brand`), its
//! pictures assets/brand/<kit>/, its colours `theme::palette`.
//!
//! Finer switches on top of a kit:
//! - `ALPHA_POS_BRAND`: the cafe's name on a fresh install (the top bar, the
//!   sign-in screen, the receipt title, the customer display). A manager can
//!   still change it in Settings → Receipt.
//! - `ALPHA_POS_UPDATE_URL`: that cafe's update manifest; empty = no updates.
//!   Never point one cafe's tills at another cafe's channel: its releases
//!   carry the other cafe's name (build.rs refuses Smart Food's channel in
//!   another kit).
//! - `ALPHA_POS_SMART_COIN=off`: Smart Food's kit without the Smart Coin
//!   programme. Kits other than Smart Food's never have it.
//!
//! A kit also carries its place: the clock, the money, the phones and the
//! language of a fresh install. Sultan Tandir is in Istanbul (UTC+3, Turkish
//! lira with kuruş, +90 phones, Turkish, cash and card only); the others are
//! in Uzbekistan (UTC+5, so'm, +998, Uzbek, the till server's own methods).

use alpha_pos_core::Money;
use alpha_pos_core::model::PaymentMethod;
use alpha_pos_core::money::{self, Currency};
use alpha_pos_core::tender::{CASH, SUM_STEPS};
use alpha_pos_core::time;
use slint::SharedString;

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

/// Whether this cafe runs Smart Coin (members, coins, gifts, perks). Without
/// it the till never shows any of it and never asks the till server for it.
pub const LOYALTY: bool = matches!(env!("ALPHA_POS_LOYALTY").as_bytes(), b"on");

/// Whether this cafe runs Smart Coin.
pub fn smart_coin() -> bool {
    LOYALTY
}

/// Who hears the recorded voice (`notifier.wav`, "your order is ready"):
/// Şehir's customers, when a number turns ready on the hall board, while the
/// kitchen gets a bell of its own. Smart Food keeps the voice as the
/// kitchen's new-order sound and a chime on the board; so does Sultan Tandir
/// (the voice is Uzbek, the cafe is in Istanbul).
pub const READY_VOICE: bool = matches!(KIT, Kit::Shehir);

/// The receipt logo built into this kit (1-bit, 576 dots across); a cafe's
/// own logo.png in the settings folder replaces it.
pub const RECEIPT_LOGO: &[u8] = include_bytes!(env!("ALPHA_POS_RECEIPT_LOGO"));

/// Whose logo the built-in receipt logo is, for Settings → Receipt.
pub fn receipt_logo_owner() -> &'static str {
    match KIT {
        Kit::Shehir => "Şehir Cafe",
        Kit::Sultan => "Sultan Tandir",
        Kit::SmartFood => "Smart Food",
    }
}

/// The last lines of a fresh receipt: the old till's wording at Smart Food
/// (with their feedback phone). Şehir Cafe's logo already carries its
/// tagline, so its receipt ends with the thanks; Sultan Tandir's customers
/// in Istanbul read it in Turkish.
pub fn receipt_thanks() -> &'static str {
    match KIT {
        Kit::Sultan => "TEŞEKKÜR EDERİZ!",
        Kit::Shehir | Kit::SmartFood => "XARIDINGIZ UCHUN RAHMAT!",
    }
}

pub fn receipt_footer() -> &'static str {
    match KIT {
        Kit::Shehir | Kit::Sultan => "",
        Kit::SmartFood => "FIKR BILDIRISH UCHUN TEL: +998 90 205 50 80",
    }
}

/// The language and the on-screen keyboard (ui/components/keyboard.slint:
/// 0 Oʻzbek, 4 Türkçe) of a fresh install; settings already there keep theirs.
pub const LANGUAGE: &str = match KIT {
    Kit::Sultan => "tr",
    Kit::Shehir | Kit::SmartFood => "uz",
};
pub const KEYBOARD_LAYOUT: i32 = match KIT {
    Kit::Sultan => 4,
    Kit::Shehir | Kit::SmartFood => 0,
};

/// The cafe's clock: Istanbul (UTC+3 all year) or Tashkent (UTC+5).
pub const UTC_OFFSET: i64 = match KIT {
    Kit::Sultan => time::ISTANBUL,
    Kit::Shehir | Kit::SmartFood => time::TASHKENT,
};

/// The cafe's money: Turkish lira with kuruş, or so'm.
pub const CURRENCY: Currency = match KIT {
    Kit::Sultan => money::TRY,
    Kit::Shehir | Kit::SmartFood => money::UZS,
};

/// Puts the whole process in the cafe's place (its clock and money for the
/// screens, receipts, reports and the log). First thing at start-up, before
/// any other thread runs.
pub fn apply() {
    time::set_utc_offset(UTC_OFFSET);
    money::set_currency(CURRENCY);
}

/// The word after an amount on the screens and receipts: "TL" in Istanbul,
/// so'm in the cashier's language elsewhere.
pub fn currency() -> SharedString {
    match KIT {
        Kit::Sultan => "TL".into(),
        Kit::Shehir | Kit::SmartFood => tr("soʻm", "сум", "sum"),
    }
}

/// An amount as the shift's totals read it: whole so'm (an average carries
/// tiyin nobody pays), but lira with their kuruş.
pub fn shown(m: Money) -> Money {
    if CURRENCY.cents { m } else { m.whole() }
}

/// The round notes quick cash offers above a bill, in whole units: Turkish
/// notes (5 to 200 TL), or so'm.
pub const CASH_STEPS: &[i64] = match KIT {
    Kit::Sultan => &[5, 10, 20, 50, 100, 200],
    Kit::Shehir | Kit::SmartFood => &SUM_STEPS,
};

/// A cash count this close to what the till expects is right (the coins
/// nobody counts): 1 000 so'm, or one lira.
pub const CASH_SLACK: Money = match KIT {
    Kit::Sultan => Money::from_sum(1),
    Kit::Shehir | Kit::SmartFood => Money::from_sum(1_000),
};

/// The card method's code at Sultan Tandir (the till server counts it with
/// the cards).
pub const CARD: &str = "CARD";

/// The payment methods this cafe takes, in order, whatever the till server
/// lists: Sultan Tandir takes cash ("Nakit") and card ("Kart") only, named in
/// the cashier's language. `None`: the till server's own list.
pub fn payment_methods() -> Option<Vec<PaymentMethod>> {
    match KIT {
        Kit::Sultan => Some(
            [(CASH, tr("Naqd", "Наличные", "Cash")), (CARD, tr("Karta", "Карта", "Card"))]
                .into_iter()
                .enumerate()
                .map(|(i, (code, label))| PaymentMethod { code: code.into(), label: label.into(), color: None, sort_order: i as i64, is_active: true })
                .collect(),
        ),
        Kit::Shehir | Kit::SmartFood => None,
    }
}

/// A payment method's name on the screens and receipts: this cafe's own
/// (Sultan Tandir's two, in the cashier's language), else the till server's
/// label; a code the list lacks (an old order paid another way) still reads
/// as its usual name.
pub fn method_name(code: &str, methods: &[PaymentMethod]) -> String {
    let own = payment_methods();
    let list = own.as_deref().unwrap_or(methods);
    list.iter().find(|m| m.code == code).map(|m| m.label.clone()).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| match code {
        CASH => tr("Naqd", "Наличные", "Cash").to_string(),
        CARD => tr("Karta", "Карта", "Card").to_string(),
        "UZCARD" => "Uzcard".into(),
        "HUMO" => "Humo".into(),
        "PAYME" => "Payme".into(),
        other => other.to_string(),
    })
}

/// Whether the shift's totals and reports have a Payme line (Uzbekistan).
pub const PAYME: bool = !matches!(KIT, Kit::Sultan);

/// Settings written by another cafe's build (a PC moved between cafes, a
/// test install) must not carry that cafe into this one: its name on the
/// receipts, its update channel, its feedback phone or its bot's QR.
pub fn clean_foreign(s: &mut crate::config::Settings) {
    if KIT == Kit::SmartFood {
        return;
    }
    let foreign = |text: &str| {
        let t = text.to_lowercase();
        let smart_food = t.contains("smartfood") || t.contains("smart food") || t.contains("smart coin") || t.contains("205 50 80");
        // Şehir Cafe's, in any other cafe's build.
        let shehir = KIT != Kit::Shehir && (t.contains("şehir") || t.contains("shehir") || t.contains("sehir cafe"));
        smart_food || shehir
    };
    if foreign(&s.update_url) {
        log::warn!("settings carried another cafe's update channel: cleared");
        s.update_url = UPDATE_URL.into();
    }
    if foreign(&s.receipt.title) {
        s.receipt.title = NAME.into();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kit_carries_its_own_cafe() {
        match KIT {
            Kit::Shehir => {
                assert!(!LOYALTY, "Şehir Cafe has no Smart Coin");
                assert!(!UPDATE_URL.contains("smartfood"));
                assert!(!receipt_footer().contains("205 50 80"));
            }
            Kit::Sultan => {
                assert!(!LOYALTY, "Sultan Tandir has no Smart Coin");
                assert!(UPDATE_URL.is_empty());
                assert_eq!(receipt_footer(), "");
                assert!(!READY_VOICE);
                // Istanbul: UTC+3, lira with kuruş, Turkish, a Turkish thanks.
                assert_eq!(UTC_OFFSET, 3 * 3600);
                assert_eq!(CURRENCY, money::TRY);
                assert_eq!(currency(), "TL");
                assert_eq!((LANGUAGE, KEYBOARD_LAYOUT), ("tr", 4));
                assert_eq!(CASH_SLACK, Money::from_sum(1));
                assert!(!PAYME);
                assert!(!receipt_thanks().contains("RAHMAT"));
            }
            Kit::SmartFood => assert!(UPDATE_URL.is_empty() || UPDATE_URL.starts_with("https://")),
        }
        if KIT != Kit::Sultan {
            // Uzbekistan, exactly as before.
            assert_eq!(UTC_OFFSET, 5 * 3600);
            assert_eq!(CURRENCY, money::UZS);
            assert_eq!((LANGUAGE, KEYBOARD_LAYOUT), ("uz", 0));
            assert_eq!(CASH_STEPS, &SUM_STEPS);
            assert_eq!(CASH_SLACK, Money::from_sum(1_000));
            assert!(PAYME && payment_methods().is_none());
            assert_eq!(receipt_thanks(), "XARIDINGIZ UCHUN RAHMAT!");
            assert_eq!(shown(Money(12_350)), Money::from_sum(124));
        }
        // The built-in receipt logo is a PNG.
        assert!(RECEIPT_LOGO.starts_with(b"\x89PNG"));
    }

    #[test]
    fn sultan_tandir_takes_cash_and_card_only() {
        let Some(methods) = payment_methods() else {
            assert_ne!(KIT, Kit::Sultan, "Sultan Tandir has its own two methods");
            return;
        };
        assert_eq!(KIT, Kit::Sultan);
        let codes: Vec<&str> = methods.iter().map(|m| m.code.as_str()).collect();
        assert_eq!(codes, [CASH, CARD], "cash, then card, in that order");
        assert!(methods.iter().all(|m| m.is_active && !m.label.is_empty()));
        // In Turkish they read Nakit and Kart.
        assert_eq!(crate::i18n::turkish("Naqd", "Cash"), Some("Nakit"));
        assert_eq!(crate::i18n::turkish("Karta", "Card"), Some("Kart"));
        // Lira keep their kuruş on the shift's totals.
        assert_eq!(shown(Money(12_350)), Money(12_350));
        // The till server's own names never show: its four seeded methods.
        let server: Vec<PaymentMethod> = [("CASH", "Naqd"), ("UZCARD", "Uzcard"), ("HUMO", "Humo"), ("PAYME", "Payme")]
            .into_iter()
            .map(|(code, label)| PaymentMethod { code: code.into(), label: label.into(), is_active: true, ..Default::default() })
            .collect();
        assert_eq!(method_name(CASH, &server), methods[0].label);
        assert_eq!(method_name(CARD, &server), methods[1].label);
        // An old order paid with a method the till no longer offers still reads.
        assert_eq!(method_name("UZCARD", &server), "Uzcard");
        assert_eq!(method_name("PAYME", &[]), "Payme");
    }

    #[test]
    fn another_cafes_settings_are_cleaned() {
        let mut s = crate::config::Settings::default();
        s.receipt.title = "Şehir Cafe".into();
        s.receipt.footer = "FIKR BILDIRISH UCHUN TEL: +998 90 205 50 80".into();
        s.update_url = "https://pos.smartfood.work/alpha-pos/updates/manifest.json".into();
        clean_foreign(&mut s);
        match KIT {
            Kit::Sultan => {
                assert_eq!(s.receipt.title, "Sultan Tandir");
                assert_eq!(s.receipt.footer, "");
                assert_eq!(s.update_url, "");
            }
            Kit::Shehir => {
                // Its own name stays; Smart Food's phone and channel go.
                assert_eq!(s.receipt.title, "Şehir Cafe");
                assert_eq!(s.receipt.footer, "");
                assert_eq!(s.update_url, "");
            }
            Kit::SmartFood => assert_eq!(s.receipt.title, "Şehir Cafe"),
        }
    }
}
