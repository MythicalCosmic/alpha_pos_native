//! brand.json, key by key: what a good pack gives and what a bad key falls
//! back to.

use alpha_pos_core::money;
use serde_json::json;

use super::*;
use crate::phone;

fn spec(v: Value) -> (Spec, Vec<String>) {
    let mut problems = Vec::new();
    let s = parse(&v, None, &mut problems);
    (s, problems)
}

/// The contract's own example (BRAND_PACK.md §1).
fn example() -> Value {
    json!({
      "schema": 1,
      "id": "sultan-tandir",
      "version": 3,
      "name": "Sultan Tandir",
      "tagline": "",
      "powered_by": true,
      "colors": { "primary": "#8B1E2D", "on_primary": "#FFFFFF", "accent": "#D4A24C", "paper": "#FBF7F2" },
      "look": "light",
      "region": {
        "country": "TR",
        "time_zone": "Europe/Istanbul",
        "utc_offset_minutes": 180,
        "currency": { "code": "TRY", "symbol": "TL", "decimals": 2, "symbol_after": true },
        "language": "tr",
        "keyboard": "tr",
        "map_center": [41.0082, 28.9784]
      },
      "payments": { "mode": "fixed", "methods": [ { "code": "CASH", "label": "Nakit" }, { "code": "CARD", "label": "Kart" } ] },
      "receipt": { "title": "SULTAN TANDIR", "thanks": "TEŞEKKÜR EDERİZ!", "footer": "" },
      "features": { "smart_coin": false, "ready_voice": false },
      "updates": { "manifest_url": "" },
      "installer": { "product_name": "Sultan Tandir POS", "shortcut_name": "Sultan Tandir POS" }
    })
}

#[test]
fn the_contracts_example_reads_without_a_problem() {
    let (s, problems) = spec(example());
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!((s.id.as_str(), s.version, s.name.as_str()), ("sultan-tandir", 3, "Sultan Tandir"));
    assert_eq!(s.colors, Colors { primary: 0x8B1E2D, on_primary: 0xFFFFFF, accent: 0xD4A24C, paper: 0xFBF7F2 });
    assert!(s.colors.two_tone());
    assert_eq!(s.look, "light");
    // Istanbul: the Turkish preset, as the pack says it.
    let r = &s.region;
    assert_eq!((r.country.as_str(), r.utc_offset, r.zone.as_str()), ("TR", 3 * 3600, "Europe/Istanbul"));
    assert_eq!(r.currency, money::TRY);
    assert_eq!((r.language.as_str(), r.keyboard, r.phone), ("tr", 4, phone::TURKEY));
    assert_eq!(r.map, (41.0082, 28.9784));
    assert_eq!(r.map_zoom, 12, "the preset's own centre keeps its zoom");
    assert_eq!(s.methods, Some(vec![("CASH".into(), "Nakit".into()), ("CARD".into(), "Kart".into())]));
    assert_eq!((s.receipt_title.as_deref(), s.receipt_thanks.as_deref(), s.receipt_footer.as_deref()), (Some("SULTAN TANDIR"), Some("TEŞEKKÜR EDERİZ!"), Some("")));
    assert!(!s.smart_coin && !s.ready_voice);
    assert_eq!(s.update_url, "");
}

#[test]
fn missing_keys_take_the_contracts_defaults() {
    let (s, problems) = spec(json!({ "schema": 1, "id": "demo-kafe", "name": "Demo Kafe", "colors": { "primary": "#1F7A8C" }, "region": { "country": "UZ" } }));
    assert!(problems.is_empty(), "{problems:?}");
    assert!(s.powered_by, "by Alpha POS unless the pack says not");
    assert_eq!(s.colors.accent, s.colors.primary, "the accent comes from the primary");
    assert_eq!(s.colors.paper, PAPER, "a warm off-white");
    assert_eq!(s.colors.on_primary, 0xFFFFFF, "white reads on a deep teal");
    assert_eq!(s.look, "light");
    assert_eq!(s.methods, None, "the till server's own methods");
    assert!(!s.smart_coin, "only Smart Food has Smart Coin");
    assert_eq!((s.receipt_title, s.receipt_thanks, s.receipt_footer), (None, None, None));
    // Uzbekistan in full: UTC+5, so'm read whole, +998, Uzbek.
    assert_eq!(s.region, Region::uzbekistan());
}

#[test]
fn another_country_brings_its_own_money_and_clock() {
    let (s, problems) = spec(json!({
        "schema": 1, "id": "almaty-cafe", "name": "Almaty Cafe", "colors": { "primary": "#B23A48" },
        "region": { "country": "kz", "time_zone": "Asia/Almaty", "currency": { "code": "KZT", "symbol": "₸", "decimals": 0 }, "language": "ru", "map_center": [43.2389, 76.8897] }
    }));
    assert!(problems.is_empty(), "{problems:?}");
    let r = &s.region;
    assert_eq!(r.country, "KZ");
    assert_eq!(r.utc_offset, 5 * 3600, "a zone without summer time is read for its offset");
    assert_eq!((r.currency.code, r.currency.word, r.currency.cents, r.currency.before), ("KZT", "₸", false, false));
    assert!(!r.own_word);
    assert_eq!((r.language.as_str(), r.keyboard), ("ru", 1), "the keyboard follows the language");
    assert_eq!(r.phone, phone::ANY, "phones as typed");
    assert_eq!((r.map, r.map_zoom), ((43.2389, 76.8897), 13));
    // A dollar goes before the amount.
    let (s, _) = spec(json!({ "region": { "country": "US", "utc_offset_minutes": -300, "currency": { "code": "usd", "symbol": "$", "decimals": 2, "symbol_after": false } } }));
    assert_eq!((s.region.currency.code, s.region.currency.before, s.region.currency.cents, s.region.utc_offset), ("USD", true, true, -5 * 3600));
    assert_eq!(s.region.currency.place("7,50"), "$7,50");
}

#[test]
fn bad_keys_fall_back_one_by_one() {
    let (s, problems) = spec(json!({
        "schema": 1,
        "id": "Not An Id!",
        "version": "three",
        "name": "  ",
        "powered_by": "yes",
        "colors": { "primary": "red", "on_primary": "#8B1E2D", "paper": "#202020" },
        "look": "neon",
        "region": { "country": "Turkey", "utc_offset_minutes": 5000, "language": "de", "keyboard": "dvorak", "map_center": [200, 0], "currency": { "code": "T", "decimals": 3 } },
        "payments": { "mode": "fixed", "methods": [ { "code": "BITCOIN" }, { "code": "cash" }, { "code": "CASH" } ] },
        "updates": { "manifest_url": "http://example.com/manifest.json" },
        "something_new": { "a till from next year": true }
    }));
    let all = problems.join("\n");
    for expected in [
        "\"name\" is missing",
        "\"id\"",
        "\"version\" must be a whole number",
        "\"powered_by\" must be true or false",
        "\"colors.primary\" must be a colour",
        "\"colors.primary\" is missing: slate",
        "\"colors.paper\" #202020 is too dark",
        "\"look\" must be light, dark or auto",
        "\"region.country\" must be two letters",
        "\"region.utc_offset_minutes\" must be minutes",
        "\"region.language\" must be uz, ru, en or tr",
        "\"region.keyboard\" must be",
        "\"region.map_center\" must be",
        "\"region.currency.code\" must be three letters",
        "\"BITCOIN\" is not one of",
        "CASH is listed twice",
        "\"updates.manifest_url\" must start with https://",
    ] {
        assert!(all.contains(expected), "no problem {expected:?} in:\n{all}");
    }
    assert!(!all.contains("something_new"), "unknown keys are ignored: {all}");
    // Every fallback is usable.
    assert_eq!((s.id.as_str(), s.version, s.name.as_str()), ("alpha-pos", 0, "Alpha POS"));
    assert!(s.powered_by);
    assert_eq!((s.colors.primary, s.colors.paper), (SLATE, PAPER));
    assert!(theme::contrast(s.colors.on_primary, s.colors.primary) >= 4.5);
    assert_eq!(s.look, "light");
    assert_eq!(s.methods, Some(vec![("CASH".into(), String::new())]));
    assert_eq!(s.update_url, "");
}

#[test]
fn on_primary_that_does_not_read_is_replaced() {
    let (s, problems) = spec(json!({ "name": "X", "colors": { "primary": "#FFD400", "on_primary": "#FFFFFF" } }));
    assert_eq!(s.colors.on_primary, theme::readable_on(0xFFD400));
    assert!(theme::contrast(s.colors.on_primary, 0xFFD400) >= 4.5);
    assert!(problems.iter().any(|p| p.contains("reads at only")), "{problems:?}");
}

#[test]
fn a_pack_without_a_primary_takes_its_marks_colour() {
    let mut problems = Vec::new();
    let s = parse(&json!({ "name": "Green" }), Some(0x00493B), &mut problems);
    assert_eq!(s.colors.primary, 0x00493B);
    assert!(problems.iter().any(|p| p.contains("the mark's own colour")));
}

#[test]
fn names_and_ids_are_kept_to_size() {
    let (s, problems) = spec(json!({ "name": "A very long restaurant name that goes on and on forever" }));
    assert_eq!(s.name, "A very long restaurant name that goes on");
    assert!(problems.iter().any(|p| p.contains("longer than 40")));
    assert!(valid_id(&s.id), "{}", s.id);
    assert_eq!(slug("Şehir Cafe & Bar!"), "ehir-cafe-bar");
    assert_eq!(slug("Demo Kafe"), "demo-kafe");
    assert!(!valid_id("a") && !valid_id("Demo") && valid_id("demo-kafe-2"));
    // An id alone names the restaurant.
    let (s, _) = spec(json!({ "id": "demo-kafe" }));
    assert_eq!(s.name, "Demo Kafe");
}

#[test]
fn server_payments_are_the_default_and_fixed_ones_are_checked() {
    let (s, _) = spec(json!({ "payments": { "mode": "server", "methods": [ { "code": "CASH" } ] } }));
    assert_eq!(s.methods, None);
    let (s, problems) = spec(json!({ "payments": { "mode": "fixed", "methods": [] } }));
    assert_eq!(s.methods, None, "nothing to take: the server's");
    assert!(problems.iter().any(|p| p.contains("no method")));
    let (s, _) = spec(json!({ "payments": { "mode": "fixed", "methods": [ { "code": "click", "label": "Click" }, { "code": "UZCARD", "label": "" } ] } }));
    assert_eq!(s.methods, Some(vec![("CLICK".into(), "Click".into()), ("UZCARD".into(), String::new())]));
}
