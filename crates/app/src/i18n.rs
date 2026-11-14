//! Languages. The screens use Slint's bundled gettext catalogs (English is
//! the source text, `lang/<code>/LC_MESSAGES/alpha-pos.po`); strings built in
//! Rust (toasts, labels, receipts) go through `tr(uz, ru, en)`. Both the
//! language and the owner's own names for the order types are process-wide:
//! receipts are also built on the print thread.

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
    match language().as_str() {
        "ru" => ru.into(),
        "en" => en.into(),
        _ => uz.into(),
    }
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
