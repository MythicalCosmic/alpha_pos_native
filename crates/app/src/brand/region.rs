//! Where a restaurant is: its clock, money, phones, language, keyboard and
//! map. Two places the till knows fully (Uzbekistan and Turkey, the kits'
//! countries); anywhere else a brand pack gives its own money and clock, and
//! phones are taken as typed.

use alpha_pos_core::Money;
use alpha_pos_core::money::{self, Currency};
use alpha_pos_core::tender::{CASH, SUM_STEPS};
use alpha_pos_core::time;

use super::{CARD, Kit};
use crate::phone::{self, Plan};

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// ISO 3166-1 alpha-2: "UZ", "TR".
    pub country: String,
    /// The IANA name for people ("Asia/Almaty"); empty: named from the offset.
    pub zone: String,
    /// The fixed offset from UTC, in seconds.
    pub utc_offset: i64,
    pub currency: Currency,
    /// The money word is the till's own for so'm, in the cashier's language
    /// (soʻm, сум, sum); otherwise `currency.word` as it is ("TL").
    pub own_word: bool,
    /// A fresh install's language ("uz", "ru", "en", "tr") and on-screen
    /// keyboard (0 Oʻzbek, 1 Русский, 2 Ўзбек, 3 English, 4 Türkçe).
    pub language: String,
    pub keyboard: i32,
    /// Where the delivery map opens, and how close.
    pub map: (f64, f64),
    pub map_zoom: i32,
    pub phone: Plan,
    /// The phone field's example.
    pub phone_hint: String,
    /// Quick cash's round notes (whole units) and a cash count's slack.
    pub cash_steps: Vec<i64>,
    pub cash_slack: Money,
}

/// Turkish notes, 5 to 200 lira.
const LIRA_STEPS: [i64; 6] = [5, 10, 20, 50, 100, 200];

impl Region {
    /// The kit's place: Istanbul for Sultan Tandir, Uzbekistan for the others.
    pub fn of_kit(kit: Kit) -> Region {
        match kit {
            Kit::Sultan => Region::turkey(),
            Kit::Shehir | Kit::SmartFood => Region::uzbekistan(),
        }
    }

    /// Uzbekistan, as the till always was: UTC+5, so'm read whole, +998,
    /// Uzbek, the map on the restaurant in Marhamat (Andijan region).
    pub fn uzbekistan() -> Region {
        Region {
            country: "UZ".into(),
            zone: String::new(),
            utc_offset: time::TASHKENT,
            currency: money::UZS,
            own_word: true,
            language: "uz".into(),
            keyboard: 0,
            map: (40.4986, 72.3330),
            map_zoom: 15,
            phone: phone::UZBEKISTAN,
            phone_hint: "90 123 45 67".into(),
            cash_steps: SUM_STEPS.to_vec(),
            cash_slack: Money::from_sum(1_000),
        }
    }

    /// Turkey (Istanbul): UTC+3 all year, lira with kuruş ("7,50 TL"), +90,
    /// Turkish with the Turkish Q keyboard, the map on the old city.
    pub fn turkey() -> Region {
        Region {
            country: "TR".into(),
            zone: String::new(),
            utc_offset: time::ISTANBUL,
            currency: money::TRY,
            own_word: false,
            language: "tr".into(),
            keyboard: 4,
            map: (41.0082, 28.9784),
            map_zoom: 12,
            phone: phone::TURKEY,
            phone_hint: "532 123 45 67".into(),
            cash_steps: LIRA_STEPS.to_vec(),
            cash_slack: Money::from_sum(1),
        }
    }

    /// Any other country: its own money and clock (the pack's), phones as
    /// typed, English until the pack says otherwise, the whole world on the map.
    pub fn elsewhere(country: &str) -> Region {
        Region {
            country: country.into(),
            zone: String::new(),
            utc_offset: 0,
            currency: money::UZS,
            own_word: true,
            language: "en".into(),
            keyboard: 3,
            map: (20.0, 0.0),
            map_zoom: 3,
            phone: phone::ANY,
            phone_hint: "+".into(),
            cash_steps: LIRA_STEPS.to_vec(),
            cash_slack: Money::from_sum(1),
        }
    }

    /// The preset of a country the till knows fully.
    pub fn preset(country: &str) -> Option<Region> {
        match country {
            "UZ" => Some(Region::uzbekistan()),
            "TR" => Some(Region::turkey()),
            _ => None,
        }
    }

    /// Takes a money of the pack's: its word, hundredths and side; quick cash
    /// and the count's slack follow it.
    pub fn set_currency(&mut self, code: &str, symbol: &str, decimals: u8, before: bool) {
        let so_m = code == "UZS" && is_so_m(symbol);
        self.own_word = so_m;
        let word: &'static str = if so_m { money::UZS.word } else { leak(symbol) };
        self.currency = Currency { code: leak(code), word, cents: decimals == 2, before };
        self.cash_steps = match code {
            "UZS" => SUM_STEPS.to_vec(),
            _ if decimals == 2 => LIRA_STEPS.to_vec(),
            // Money counted whole in thousands (tenge, won…).
            _ => vec![1_000, 5_000, 10_000, 50_000, 100_000],
        };
        self.cash_slack = if code == "UZS" { Money::from_sum(1_000) } else { Money::from_sum(1) };
    }
}

/// A pack's strings live as long as the process (set once at start-up).
fn leak(text: &str) -> &'static str {
    match text {
        "UZS" => "UZS",
        "TRY" => "TRY",
        "TL" => "TL",
        _ => Box::leak(text.to_string().into_boxed_str()),
    }
}

/// The ways so'm is written: the till then says it in the cashier's language.
fn is_so_m(symbol: &str) -> bool {
    let s = symbol.trim().to_lowercase().replace(['ʻ', '‘', '’', '`', '\''], "");
    matches!(s.as_str(), "" | "som" | "sum" | "сум" | "сўм" | "uzs")
}

/// The offset of a time zone that keeps one all year (no daylight saving),
/// in minutes: what a pack without `utc_offset_minutes` can still be read by.
pub fn zone_offset(zone: &str) -> Option<i32> {
    Some(match zone {
        "Asia/Tashkent" | "Asia/Samarkand" | "Asia/Almaty" | "Asia/Qostanay" | "Asia/Aqtobe" | "Asia/Dushanbe" | "Asia/Ashgabat" | "Asia/Karachi" => 300,
        "Europe/Istanbul" | "Europe/Moscow" | "Europe/Minsk" | "Asia/Riyadh" | "Asia/Qatar" | "Asia/Kuwait" | "Asia/Baghdad" => 180,
        "Asia/Bishkek" | "Asia/Dhaka" | "Asia/Omsk" => 360,
        "Asia/Baku" | "Asia/Tbilisi" | "Asia/Yerevan" | "Asia/Dubai" | "Asia/Muscat" | "Europe/Samara" => 240,
        "Asia/Kolkata" | "Asia/Calcutta" => 330,
        "Asia/Yekaterinburg" => 300,
        "Asia/Novosibirsk" | "Asia/Bangkok" | "Asia/Jakarta" | "Asia/Ho_Chi_Minh" => 420,
        "Asia/Shanghai" | "Asia/Singapore" | "Asia/Kuala_Lumpur" | "Asia/Hong_Kong" => 480,
        "Asia/Seoul" | "Asia/Tokyo" => 540,
        "UTC" | "Etc/UTC" | "Africa/Abidjan" | "Atlantic/Reykjavik" => 0,
        _ => return None,
    })
}

/// A fresh receipt's thanks in the restaurant's language.
pub fn thanks(language: &str) -> &'static str {
    match language {
        "tr" => "TEŞEKKÜR EDERİZ!",
        "ru" => "СПАСИБО ЗА ПОКУПКУ!",
        "en" => "THANK YOU!",
        _ => "XARIDINGIZ UCHUN RAHMAT!",
    }
}

/// The on-screen keyboard that goes with a language.
pub fn keyboard_for(language: &str) -> i32 {
    match language {
        "ru" => 1,
        "en" => 3,
        "tr" => 4,
        _ => 0,
    }
}

/// A keyboard's name in a pack ("uz", "ru", "uz-cyrl", "en", "tr").
pub fn keyboard_named(name: &str) -> Option<i32> {
    Some(match name {
        "uz" => 0,
        "ru" => 1,
        "uz-cyrl" => 2,
        "en" => 3,
        "tr" => 4,
        _ => return None,
    })
}

/// Whether a method's label in a pack is just its usual name (in any of the
/// till's languages, or none at all): the till then names it in the
/// cashier's language, as the kits do ("Nakit" in Turkish, "Наличные" in
/// Russian).
pub fn usual_name(code: &str, label: &str) -> bool {
    let l = label.trim().to_lowercase();
    if l.is_empty() || l == code.to_lowercase() {
        return true;
    }
    let names: &[&str] = match code {
        CASH => &["naqd", "naqd pul", "наличные", "нақд", "cash", "nakit"],
        CARD => &["karta", "карта", "card", "kart", "kredi kartı", "banka kartı"],
        "UZCARD" => &["uzcard"],
        "HUMO" => &["humo"],
        "PAYME" => &["payme"],
        "CLICK" => &["click"],
        _ => &[],
    };
    names.contains(&l.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presets_are_the_kits_places() {
        let uz = Region::uzbekistan();
        assert_eq!((uz.utc_offset, uz.currency, uz.language.as_str(), uz.keyboard), (5 * 3600, money::UZS, "uz", 0));
        assert_eq!(uz.phone, phone::UZBEKISTAN);
        assert!(uz.own_word);
        let tr = Region::turkey();
        assert_eq!((tr.utc_offset, tr.currency, tr.language.as_str(), tr.keyboard), (3 * 3600, money::TRY, "tr", 4));
        assert_eq!(tr.phone, phone::TURKEY);
        assert_eq!(tr.cash_steps, LIRA_STEPS);
        assert_eq!(Region::preset("UZ"), Some(uz));
        assert_eq!(Region::preset("KZ"), None);
    }

    #[test]
    fn a_packs_money_is_taken_as_it_says() {
        let mut r = Region::elsewhere("KZ");
        r.set_currency("KZT", "₸", 0, false);
        assert_eq!((r.currency.code, r.currency.word, r.currency.cents), ("KZT", "₸", false));
        assert!(!r.own_word);
        assert_eq!(r.cash_steps, [1_000, 5_000, 10_000, 50_000, 100_000]);
        let mut r = Region::elsewhere("US");
        r.set_currency("USD", "$", 2, true);
        assert!(r.currency.cents && r.currency.before);
        assert_eq!(r.currency.place("7,50"), "$7,50");
        // So'm, however it is spelt, is said in the cashier's language.
        let mut r = Region::uzbekistan();
        r.set_currency("UZS", "so'm", 0, false);
        assert!(r.own_word);
        assert_eq!(r.currency, money::UZS);
        assert_eq!(r.cash_slack, Money::from_sum(1_000));
    }

    #[test]
    fn usual_method_names_follow_the_cashier() {
        assert!(usual_name(CASH, "Nakit") && usual_name(CASH, "") && usual_name(CARD, "Kart") && usual_name("PAYME", "PAYME"));
        assert!(!usual_name(CASH, "Kassa 2") && !usual_name(CARD, "Visa / Mastercard"));
    }

    #[test]
    fn zones_without_daylight_saving_have_their_offset() {
        assert_eq!(zone_offset("Europe/Istanbul"), Some(180));
        assert_eq!(zone_offset("Asia/Tashkent"), Some(300));
        assert_eq!(zone_offset("Europe/Berlin"), None, "summer time: the pack must say");
        assert_eq!(keyboard_named("uz-cyrl"), Some(2));
        assert_eq!(keyboard_for("tr"), 4);
    }
}
