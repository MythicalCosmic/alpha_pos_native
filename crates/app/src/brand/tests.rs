//! The kit as it always was, packs read from folders and archives, and
//! settings that move from one brand to another.

use alpha_pos_core::tender::SUM_STEPS;

use super::*;

#[test]
fn a_kit_carries_its_own_cafe() {
    // Unit tests never read a pack: the brand is the build's kit.
    assert!(pack().is_none() && colors().is_none());
    let r = &get().region;
    match KIT {
        Kit::Shehir => {
            assert!(!smart_coin(), "Şehir Cafe has no Smart Coin");
            assert!(!update_url().contains("smartfood"));
            assert!(!receipt_footer().contains("205 50 80"));
            assert!(ready_voice());
        }
        Kit::Sultan => {
            assert!(!smart_coin(), "Sultan Tandir has no Smart Coin");
            assert!(update_url().is_empty());
            assert_eq!(receipt_footer(), "");
            assert!(!ready_voice());
            // Istanbul: UTC+3, lira with kuruş, Turkish, a Turkish thanks.
            assert_eq!(r.utc_offset, 3 * 3600);
            assert_eq!(r.currency, money::TRY);
            assert_eq!(currency(), "TL");
            assert_eq!((language(), keyboard_layout()), ("tr", 4));
            assert_eq!(cash_slack(), Money::from_sum(1));
            assert!(!payme());
            assert!(!receipt_thanks().contains("RAHMAT"));
            assert_eq!(look(), "saffron");
        }
        Kit::SmartFood => {
            assert!(update_url().is_empty() || update_url().starts_with("https://"));
            assert_eq!(look(), "day");
        }
    }
    if KIT != Kit::Sultan {
        // Uzbekistan, exactly as before.
        assert_eq!(r.utc_offset, 5 * 3600);
        assert_eq!(r.currency, money::UZS);
        assert_eq!((language(), keyboard_layout()), ("uz", 0));
        assert_eq!(cash_steps(), &SUM_STEPS);
        assert_eq!(cash_slack(), Money::from_sum(1_000));
        assert!(payme() && payment_methods().is_none());
        assert_eq!(receipt_thanks(), "XARIDINGIZ UCHUN RAHMAT!");
        assert_eq!(shown(Money(12_350)), Money::from_sum(124));
        assert_eq!(map_home(), ((40.4986, 72.3330), 15));
    }
    assert_eq!(name(), receipt_title());
    // The built-in receipt logo is a PNG.
    assert!(receipt_logo().starts_with(b"\x89PNG"));
    assert_eq!(flavour(), Some(KIT));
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

// --- Packs on disk ------------------------------------------------------------------

/// A folder of its own for one test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("alpha-pos-brand-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn put(&self, name: &str, bytes: &[u8]) -> &Folder {
        std::fs::write(self.0.join(name), bytes).unwrap();
        self
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An RGBA PNG of one colour, `w` × `h`.
fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = ::png::Encoder::new(&mut out, w, h);
    e.set_color(::png::ColorType::Rgba);
    e.set_depth(::png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&rgba.repeat((w * h) as usize)).unwrap();
    out
}

const DEMO: &str = r##"{
  "schema": 1, "id": "demo-kafe", "version": 2, "name": "Demo Kafe", "tagline": "Har kuni yangi non",
  "colors": { "primary": "#1F7A8C", "accent": "#E0A100" },
  "look": "auto",
  "region": { "country": "UZ", "time_zone": "Asia/Tashkent", "utc_offset_minutes": 300,
              "currency": { "code": "UZS", "symbol": "so'm", "decimals": 0, "symbol_after": true }, "language": "uz", "keyboard": "uz" },
  "receipt": { "thanks": "RAHMAT, YANA KELING!" },
  "updates": { "manifest_url": "https://updates.example.com/demo-kafe/manifest.json" }
}"##;

#[test]
fn a_pack_folder_dresses_the_brand() {
    let f = Folder::new("folder");
    f.put("brand.json", DEMO.as_bytes()).put("mark.png", &png(600, 600, [31, 122, 140, 255])).put("wordmark.png", &png(900, 300, [20, 20, 20, 255]));
    let b = inspect(&f.0).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let p = b.pack.as_ref().unwrap();
    assert_eq!((p.id.as_str(), p.version), ("demo-kafe", 2));
    assert_eq!((b.name.as_str(), b.tagline.as_str()), ("Demo Kafe", "Har kuni yangi non"));
    assert_eq!(b.colors.unwrap().primary, 0x1F7A8C);
    assert_eq!(b.look, "auto");
    // Uzbekistan in full, with the zone named as the pack names it; so'm,
    // however it is spelt, is the till's own word.
    assert_eq!(b.region, Region { zone: "Asia/Tashkent".into(), ..Region::uzbekistan() });
    // Receipt texts: the title is the name, the thanks the pack's, no footer.
    assert_eq!((b.receipt_title.as_str(), b.receipt_thanks.as_str(), b.receipt_footer.as_str()), ("Demo Kafe", "RAHMAT, YANA KELING!", ""));
    assert_eq!(b.update_url, "https://updates.example.com/demo-kafe/manifest.json");
    assert!(!b.smart_coin && !b.ready_voice);
    // The pictures, sized for the screens.
    let mark = b.art.mark.as_ref().unwrap();
    assert_eq!((mark.width, mark.height), (600, 600));
    assert_eq!(b.art.mark_small.as_ref().map(|m| (m.width, m.height)), Some((128, 128)));
    assert_eq!(b.art.wordmark.as_ref().map(|w| (w.width, w.height)), Some((900, 300)));
    assert!(b.art.wordmark_dark.is_none() && b.art.splash.is_none());
    // No receipt.png: one is made, 576 dots across.
    let logo = super::picture::header(&b.receipt_logo).unwrap();
    assert!(logo.width == 576 && logo.one_bit && logo.height <= 400);
}

#[test]
fn an_alphabrand_archive_reads_like_its_folder() {
    let f = Folder::new("archive");
    let mark = png(512, 512, [139, 30, 45, 255]);
    let archive = super::zip::tests::zip(&[("demo-kafe/brand.json", DEMO.as_bytes()), ("demo-kafe/mark.png", &mark)], true);
    f.put("demo-kafe.alphabrand", &archive);
    let b = inspect(&f.0.join("demo-kafe.alphabrand")).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(b.name, "Demo Kafe");
    assert!(b.art.mark.is_some());
    // A setup may leave the archive in the brand folder: found there too.
    assert!(pack::present(&f.0));
    assert_eq!(inspect(&f.0).unwrap().name, "Demo Kafe");
}

#[test]
fn a_bad_picture_falls_back_on_its_own() {
    let f = Folder::new("bad-art");
    f.put("brand.json", DEMO.as_bytes())
        .put("mark.png", &png(300, 200, [31, 122, 140, 255]))
        .put("wordmark.png", b"this is not a png")
        .put("wordmark-dark.png", &png(200, 200, [255, 255, 255, 255]))
        .put("splash.png", &png(800, 800, [31, 122, 140, 255]))
        .put("receipt.png", &png(576, 900, [0, 0, 0, 255]))
        .put("app.ico", b"nope");
    let b = inspect(&f.0).unwrap();
    let all = b.problems.join("\n");
    for expected in [
        "mark.png is 300x200 px, not square",
        "mark.png is 300x200 px (at least 512 x 512",
        "wordmark.png: not a PNG",
        "wordmark-dark.png is 200x200 px, not a horizontal logo",
        "splash.png is 800x800 px, not 16:9",
        "receipt.png is 576x900 px, taller than 400",
        "app.ico: not a Windows icon",
    ] {
        assert!(all.contains(expected), "no problem {expected:?} in:\n{all}");
    }
    // Each line says which pack it is about.
    assert!(b.problems.iter().all(|p| p.starts_with("brand pack ")));
    // What was usable is used: the mark, squared; the splash, cut to fill.
    assert_eq!(b.art.mark.as_ref().map(|m| (m.width, m.height)), Some((300, 300)));
    assert!(b.art.wordmark.is_none() && b.art.wordmark_dark.is_none());
    assert!(b.art.splash.is_some());
    assert!(super::picture::header(&b.receipt_logo).unwrap().width == 576, "a receipt logo made from the mark");
}

#[test]
fn a_pack_without_a_mark_still_shows_its_name() {
    let f = Folder::new("no-mark");
    f.put("brand.json", br##"{ "schema": 1, "id": "plain", "name": "Plain", "colors": { "primary": "#2F6BDB" }, "region": { "country": "TR" } }"##);
    let b = inspect(&f.0).unwrap();
    assert!(b.art.mark.is_none() && b.art.mark_small.is_none());
    assert!(b.problems.iter().any(|p| p.contains("mark.png is missing")));
    // The receipt still has a logo: the name alone.
    assert!(super::picture::header(&b.receipt_logo).unwrap().height > 0);
    assert_eq!(b.region, Region::turkey());
    assert_eq!(b.receipt_thanks, "TEŞEKKÜR EDERİZ!", "a Turkish thanks for a Turkish till");
}

#[test]
fn packs_that_cannot_be_read_are_refused_whole() {
    let f = Folder::new("refused");
    assert!(inspect(&f.0).unwrap_err().contains("brand.json is missing"));
    f.put("brand.json", b"{ not json");
    assert!(inspect(&f.0).unwrap_err().contains("not valid JSON"));
    f.put("brand.json", br#"{ "schema": 2, "name": "Future" }"#);
    assert!(inspect(&f.0).unwrap_err().contains("newer than this till reads"));
    f.put("brand.json", br#"[1, 2]"#);
    assert!(inspect(&f.0).unwrap_err().contains("not a JSON object"));
    // A byte-order mark (Notepad) is fine.
    f.put("brand.json", "\u{feff}{ \"schema\": 1, \"name\": \"Notepad\" }".as_bytes());
    assert_eq!(inspect(&f.0).unwrap().name, "Notepad");
    // Too large to be a pack.
    let big = f.0.join("big.alphabrand");
    std::fs::write(&big, vec![0u8; (pack::MAX_ARCHIVE + 1) as usize]).unwrap();
    assert!(inspect(&big).unwrap_err().contains("more than the 8 MiB"));
    assert!(inspect(&f.0.join("nowhere")).is_err());
}

#[test]
fn an_install_code_pack_replaces_the_old_one_whole() {
    let f = Folder::new("install");
    let dir = f.0.join("brand");
    let archive = |name: &str| {
        let json = DEMO.replace("Demo Kafe", name);
        super::zip::tests::zip(&[("brand.json", json.as_bytes()), ("mark.png", &png(512, 512, [31, 122, 140, 255]))], true)
    };
    let info = install_into(&archive("First"), &dir).unwrap();
    assert_eq!((info.id.as_str(), info.version), ("demo-kafe", 2));
    assert_eq!(inspect(&dir).unwrap().name, "First");
    install_into(&archive("Second"), &dir).unwrap();
    assert_eq!(inspect(&dir).unwrap().name, "Second");
    assert_eq!(inspect(&f.0.join("brand.old")).unwrap().name, "First", "the pack before is kept aside");
    // A pack that does not read never replaces the one there.
    let broken = super::zip::tests::zip(&[("brand.json", b"{ broken")], true);
    assert!(install_into(&broken, &dir).is_err());
    assert_eq!(inspect(&dir).unwrap().name, "Second");
    assert!(install_into(b"not a zip", &dir).is_err());
}

// --- Settings moving between brands -----------------------------------------------

fn demo_record() -> Record {
    Record {
        id: "demo-kafe".into(),
        version: 2,
        title: "Demo Kafe".into(),
        thanks: "RAHMAT, YANA KELING!".into(),
        footer: String::new(),
        update_url: "https://updates.example.com/demo-kafe/manifest.json".into(),
        look: "auto".into(),
        language: "uz".into(),
        keyboard_layout: 0,
    }
}

#[test]
fn a_new_brand_takes_over_what_nobody_changed() {
    // A settings file from before brand packs, as the kit left it…
    let mut s = crate::config::Settings::default();
    s.brand = Record::default();
    // …where a manager changed the footer and chose Night.
    s.receipt.footer = "Tel: +998 71 000 00 00".into();
    s.look = "night".into();
    move_to(&mut s, kit_record(), demo_record());
    assert_eq!(s.receipt.title, "Demo Kafe");
    assert_eq!(s.receipt.thanks, "RAHMAT, YANA KELING!");
    assert_eq!(s.update_url, "https://updates.example.com/demo-kafe/manifest.json", "never the kit's channel under another brand");
    assert_eq!(s.receipt.footer, "Tel: +998 71 000 00 00", "what staff wrote stays");
    assert_eq!(s.look, "night", "the look staff chose stays");
    assert_eq!(s.brand, demo_record(), "the file now says whose defaults it has");
    // The same brand again: nothing moves.
    s.receipt.title = "DEMO KAFE CHILONZOR".into();
    move_to(&mut s, kit_record(), demo_record());
    assert_eq!(s.receipt.title, "DEMO KAFE CHILONZOR");
    // A new version of the pack: only its changed, untouched defaults follow.
    let mut v3 = demo_record();
    v3.version = 3;
    v3.thanks = "KATTA RAHMAT!".into();
    move_to(&mut s, kit_record(), v3.clone());
    assert_eq!((s.receipt.thanks.as_str(), s.receipt.title.as_str()), ("KATTA RAHMAT!", "DEMO KAFE CHILONZOR"));
    assert_eq!(s.brand.version, 3);
}

#[test]
fn the_brand_record_is_empty_in_older_settings() {
    let mut old = serde_json::to_value(crate::config::Settings::default()).unwrap();
    old.as_object_mut().unwrap().remove("brand");
    let (s, intact) = crate::config::Settings::parse(old.to_string().as_bytes());
    assert!(intact);
    assert_eq!(s.brand, Record::default(), "a file from before brand packs: whose defaults it has is not known");
    // A fresh file knows.
    assert_eq!(crate::config::Settings::default().brand, record());
    assert_eq!(record().id, kit::ID);
}
