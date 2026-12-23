//! Languages. The screens use Slint's bundled gettext catalogs (English is
//! the source text, `lang/<code>/LC_MESSAGES/alpha-pos.po`); strings built in
//! Rust (toasts, labels, receipts) go through `tr(uz, ru, en)`. Turkish has
//! no argument of its own: `i18n_tr.rs` holds it, keyed by the English text
//! (or by the Uzbek one where the English is the server's own message), and
//! anything not in it is shown in English. Both the language and the owner's
//! own names for the order types are process-wide: receipts are also built on
//! the print thread.

use std::sync::RwLock;

use alpha_pos_core::model::OrderType;
use slint::SharedString;

static LANG: RwLock<String> = RwLock::new(String::new());
static ORDER_LABELS: RwLock<[String; 3]> = RwLock::new([String::new(), String::new(), String::new()]);

pub fn set_language(lang: &str) {
    if let Ok(mut l) = LANG.write() {
        *l = lang.to_string();
    }
}

pub fn language() -> String {
    LANG.read().map(|l| if l.is_empty() { "uz".to_string() } else { l.clone() }).unwrap_or_else(|_| "uz".into())
}

/// Switches the screens' bundled translations.
pub fn select_ui_language(lang: &str) {
    let lang = if lang == "en" { "" } else { lang };
    let _ = slint::select_bundled_translation(lang);
}

/// A string built in Rust, in the current language.
pub fn tr(uz: &str, ru: &str, en: &str) -> SharedString {
    pick(&language(), uz, ru, en).into()
}

fn pick<'a>(lang: &str, uz: &'a str, ru: &'a str, en: &'a str) -> &'a str {
    match lang {
        "ru" => ru,
        "en" => en,
        "tr" => turkish(uz, en).unwrap_or(en),
        _ => uz,
    }
}

/// The Turkish for a string: by its English text, else by its Uzbek one
/// (the server's messages, whose English is whatever the server said).
pub(crate) fn turkish(uz: &str, en: &str) -> Option<&'static str> {
    find(crate::i18n_tr::BY_EN, en).or_else(|| find(crate::i18n_tr::BY_UZ, uz))
}

fn find(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| table[i].1)
}

/// Upper case as the language writes it (Turkish: i -> İ, ı -> I).
pub fn upper(text: &str) -> String {
    upper_in(&language(), text)
}

fn upper_in(lang: &str, text: &str) -> String {
    if lang == "tr" { text.replace('i', "İ").to_uppercase() } else { text.to_uppercase() }
}

/// The owner's names for dine in, takeaway and delivery (empty = default).
pub fn set_order_labels(labels: &[String]) {
    if let Ok(mut l) = ORDER_LABELS.write() {
        for (i, slot) in l.iter_mut().enumerate() {
            *slot = labels.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
        }
    }
}

/// What an order type is called on screens and receipts.
pub fn order_type_label(t: OrderType) -> SharedString {
    let i = match t {
        OrderType::Hall => 0,
        OrderType::Pickup => 1,
        OrderType::Delivery => 2,
    };
    if let Some(own) = ORDER_LABELS.read().ok().map(|l| l[i].clone()).filter(|l| !l.is_empty()) {
        return own.into();
    }
    match t {
        OrderType::Hall => tr("Zalda", "В зале", "Dine in"),
        OrderType::Pickup => tr("Olib ketish", "С собой", "Takeaway"),
        OrderType::Delivery => tr("Yetkazish", "Доставка", "Delivery"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::i18n_tr::{BY_EN, BY_UZ};

    #[test]
    fn turkish_comes_from_the_tables() {
        assert_eq!(pick("tr", "Zalda", "В зале", "Dine in"), "Salonda");
        assert_eq!(pick("tr", "Smena", "Смена", "Shift"), "Vardiya");
        assert_eq!(pick("tr", "Naqd", "Наличные", "Cash"), "Nakit");
        // The server's own English is found by the Uzbek text.
        assert_eq!(pick("tr", "Buyurtma topilmadi", "Заказ не найден", "Order not found"), find(BY_UZ, "Buyurtma topilmadi").unwrap());
        // Not translated yet: English.
        assert_eq!(pick("tr", "Yangi gap", "Новое", "Something brand new"), "Something brand new");
        // The other languages are untouched.
        assert_eq!(pick("uz", "Smena", "Смена", "Shift"), "Smena");
        assert_eq!(pick("ru", "Smena", "Смена", "Shift"), "Смена");
        assert_eq!(pick("en", "Smena", "Смена", "Shift"), "Shift");
        assert_eq!(upper_in("tr", "Pazartesi"), "PAZARTESİ");
        assert_eq!(upper_in("tr", "Salı"), "SALI");
        assert_eq!(upper_in("en", "Friday"), "FRIDAY");
    }

    #[test]
    fn the_turkish_tables_are_sorted() {
        for table in [BY_EN, BY_UZ] {
            if let Some(w) = table.windows(2).find(|w| w[0].0 >= w[1].0) {
                panic!("i18n_tr.rs: keep the keys sorted and unique: {:?} comes before {:?}", w[0].0, w[1].0);
            }
        }
    }

    /// Every `tr(uz, ru, "English")` (and errors.rs `say(uz, ru)`) in the
    /// app has its Turkish: a new string shows up here.
    #[test]
    fn every_rust_string_has_turkish() {
        let mut missing = Vec::new();
        let mut checked = 0;
        for path in files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "rs") {
            if path.ends_with("i18n_tr.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (call, args) in [("tr(", 3), ("say(", 2)] {
                for (at, _) in text.match_indices(call) {
                    if text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                        continue;
                    }
                    let Some((uz, rest)) = literal(&text[at + call.len()..]) else { continue };
                    let Some((_, rest)) = comma(rest).and_then(literal) else { continue };
                    let en = if args == 3 { comma(rest).and_then(literal).map(|(en, _)| en) } else { None };
                    checked += 1;
                    let found = match &en {
                        Some(en) => find(BY_EN, en).is_some(),
                        // The English is the server's or the system's own words.
                        None => find(BY_UZ, &uz).is_some(),
                    };
                    if !found {
                        missing.push(format!("{}: {}", path.display(), en.unwrap_or(uz)));
                    }
                }
            }
        }
        assert!(checked > 300, "only {checked} tr() calls found");
        assert!(missing.is_empty(), "add these to crates/app/src/i18n_tr.rs (sorted):\n{}", missing.join("\n"));
    }

    /// Every `@tr("…")` on the screens has a Turkish line in lang/tr.
    #[test]
    fn every_screen_string_has_turkish() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let po = std::fs::read_to_string(root.join("lang/tr/LC_MESSAGES/alpha-pos.po")).unwrap();
        let mut turkish = HashMap::new();
        let mut lines = po.lines();
        while let Some(line) = lines.next() {
            if let Some(id) = line.strip_prefix("msgid \"").and_then(|l| l.strip_suffix('"')) {
                let text = lines.next().and_then(|l| l.strip_prefix("msgstr \"")).and_then(|l| l.strip_suffix('"')).unwrap_or("");
                turkish.insert(id.to_string(), text.to_string());
            }
        }
        let mut missing = Vec::new();
        for path in files(&root.join("ui"), "slint") {
            let text = std::fs::read_to_string(&path).unwrap();
            for (at, _) in text.match_indices("@tr(\"") {
                // Kept escaped, as the catalogue writes it.
                let rest = &text[at + 5..];
                let mut end = 0;
                let bytes = rest.as_bytes();
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let id = &rest[..end];
                if turkish.get(id).is_none_or(|t| t.is_empty()) {
                    missing.push(format!("{}: {id}", path.display()));
                }
            }
        }
        assert!(turkish.len() > 400, "lang/tr has only {} strings", turkish.len());
        assert!(missing.is_empty(), "add these to lang/tr/LC_MESSAGES/alpha-pos.po:\n{}", missing.join("\n"));
    }

    fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut dirs = vec![dir.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == ext) {
                    out.push(path);
                }
            }
        }
        out
    }

    /// Spaces and line comments.
    fn skip(mut s: &str) -> &str {
        loop {
            s = s.trim_start();
            match s.strip_prefix("//") {
                Some(r) => s = r.find('\n').map_or("", |i| &r[i..]),
                None => return s,
            }
        }
    }

    fn comma(s: &str) -> Option<&str> {
        skip(s).strip_prefix(',')
    }

    /// A plain Rust string literal at the start of `s`: its text and the rest.
    fn literal(s: &str) -> Option<(String, &str)> {
        let s = skip(s);
        let body = s.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = body.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, &body[i + 1..])),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    'u' => {
                        let hex: String = chars.by_ref().map(|(_, c)| c).take_while(|c| *c != '}').filter(|c| *c != '{').collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    '\n' => {
                        while chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
                            chars.next();
                        }
                    }
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
        None
    }
}
