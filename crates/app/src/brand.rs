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
/// tagline, so its receipt ends with the thanks.
pub fn receipt_thanks() -> &'static str {
    "XARIDINGIZ UCHUN RAHMAT!"
}

pub fn receipt_footer() -> &'static str {
    match KIT {
        Kit::Shehir | Kit::Sultan => "",
        Kit::SmartFood => "FIKR BILDIRISH UCHUN TEL: +998 90 205 50 80",
    }
}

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
            }
            Kit::SmartFood => assert!(UPDATE_URL.is_empty() || UPDATE_URL.starts_with("https://")),
        }
        // The built-in receipt logo is a PNG.
        assert!(RECEIPT_LOGO.starts_with(b"\x89PNG"));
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
