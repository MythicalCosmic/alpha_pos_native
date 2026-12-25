//! Customers' phone numbers in the cafe's country, as the till keeps them:
//! digits only, country code first. Uzbekistan (+998, 9 national digits:
//! "90 123 45 67"); Turkey, at Sultan Tandir in Istanbul (+90, 10 national
//! digits, mobiles 5XX XXX XX XX), typed as 05XX…, 5XX… or +90…; any other
//! country of a brand pack: as typed, the way E.164 writes it (the country
//! code and the number, 7 to 15 digits). The phone field's example is the
//! brand's (`Brand.phone-hint`).

/// A country's numbering: its calling code and how many digits follow it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub country: &'static str,
    pub national: usize,
}

pub const UZBEKISTAN: Plan = Plan { country: "998", national: 9 };
pub const TURKEY: Plan = Plan { country: "90", national: 10 };
/// Any other country: numbers are kept as typed (no national rules), and the
/// last 7 digits match a caller.
pub const ANY: Plan = Plan { country: "", national: 7 };

/// The cafe's country (its brand's region).
pub fn plan() -> Plan {
    crate::brand::get().region.phone
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// The whole number, country code first ("998901234567", "905321234567");
/// None until it is whole.
pub fn full(text: &str) -> Option<String> {
    full_in(plan(), text)
}

pub fn full_in(plan: Plan, text: &str) -> Option<String> {
    let d = digits(text);
    if plan == ANY {
        // "+49 171 1234567" and "0049 171…" alike; a local number as typed.
        let d = d.strip_prefix("00").map_or(d.as_str(), |rest| rest);
        return (7..=15).contains(&d.len()).then(|| d.to_string());
    }
    if plan == TURKEY {
        // "0090 532…" and "+90 532…" alike; national numbers never start with 0.
        let d = d.strip_prefix("00").map_or(d.as_str(), |rest| rest);
        let national = match d.len() {
            12 if d.starts_with("90") => &d[2..],
            11 if d.starts_with('0') => &d[1..],
            10 => d,
            _ => return None,
        };
        return national.starts_with(['2', '3', '4', '5', '8', '9']).then(|| format!("90{national}"));
    }
    // Uzbekistan, as the till always read it.
    match d.len() {
        9 => Some(format!("998{d}")),
        12 if d.starts_with("998") => Some(d),
        _ => None,
    }
}

/// A kept number without its country code, as the phone field shows it.
pub fn national(phone: &str) -> String {
    let plan = plan();
    if plan == ANY {
        return phone.to_string();
    }
    if plan == TURKEY {
        // Only a whole number loses its 90 (a national number may start with 9).
        return phone.strip_prefix("90").filter(|rest| rest.len() == TURKEY.national).unwrap_or(phone).to_string();
    }
    phone.strip_prefix("998").unwrap_or(phone).to_string()
}

/// "+998 90 123 45 67", "+90 532 123 45 67": a whole number in groups, so the
/// cashier can read it out or call it back; anything else as it came.
pub fn pretty(phone: &str) -> String {
    pretty_in(plan(), phone, false)
}

/// The same, and a caller's national digits alone grouped too ("90 123 45
/// 67", "532 123 45 67"), as the operator phones send them.
pub fn pretty_any(number: &str) -> String {
    pretty_in(plan(), number, true)
}

fn pretty_in(plan: Plan, phone: &str, national_too: bool) -> String {
    let d = digits(phone);
    match d.len() {
        12 if d.starts_with("998") => format!("+998 {} {} {} {}", &d[3..5], &d[5..8], &d[8..10], &d[10..12]),
        12 if plan == TURKEY && d.starts_with("90") => format!("+90 {} {} {} {}", &d[2..5], &d[5..8], &d[8..10], &d[10..12]),
        9 if national_too && plan == UZBEKISTAN => format!("{} {} {} {}", &d[0..2], &d[2..5], &d[5..7], &d[7..9]),
        10 if national_too && plan == TURKEY => format!("{} {} {} {}", &d[0..3], &d[3..6], &d[6..8], &d[8..10]),
        _ => phone.to_string(),
    }
}

/// The last national digits, to match a caller's number however it was
/// written (with or without the country code or a leading 0).
pub fn tail(number: &str) -> Option<String> {
    let d = digits(number);
    let n = plan().national;
    (d.len() >= n).then(|| d[d.len() - n..].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uzbek_numbers_read_as_they_always_did() {
        let p = UZBEKISTAN;
        assert_eq!(full_in(p, "90 123 45 67").as_deref(), Some("998901234567"));
        assert_eq!(full_in(p, "+998 (90) 123-45-67").as_deref(), Some("998901234567"));
        assert_eq!(full_in(p, "90 123"), None);
        assert_eq!(full_in(p, "0 90 123 45 67"), None, "never accepted a leading 0");
        assert_eq!(full_in(p, "905321234567"), None, "not an Uzbek number");
        assert_eq!(pretty_in(p, "998901234567", false), "+998 90 123 45 67");
        assert_eq!(pretty_in(p, "901234567", false), "901234567");
        assert_eq!(pretty_in(p, "901234567", true), "90 123 45 67");
        assert_eq!(pretty_in(p, "998901234о5", false), "998901234о5");
    }

    #[test]
    fn turkish_numbers_take_every_usual_spelling() {
        let p = TURKEY;
        for typed in ["0532 123 45 67", "05321234567", "532 123 45 67", "5321234567", "+90 532 123 45 67", "+90 (532) 123-45-67", "00905321234567", "905321234567"] {
            assert_eq!(full_in(p, typed).as_deref(), Some("905321234567"), "{typed}");
        }
        // An Istanbul landline (212) too.
        assert_eq!(full_in(p, "0212 555 12 34").as_deref(), Some("902125551234"));
        // Not whole yet, or not a Turkish number.
        assert_eq!(full_in(p, "532 123 45"), None);
        assert_eq!(full_in(p, "0532 123 45 6"), None);
        assert_eq!(full_in(p, "0012345678"), None);
        assert_eq!(full_in(p, "+90 0532 123 45 67"), None);
        assert_eq!(full_in(p, "998901234567"), None);
        assert_eq!(pretty_in(p, "905321234567", false), "+90 532 123 45 67");
        assert_eq!(pretty_in(p, "+905321234567", true), "+90 532 123 45 67");
        assert_eq!(pretty_in(p, "5321234567", true), "532 123 45 67");
        assert_eq!(pretty_in(p, "5321234567", false), "5321234567");
        // A Uzbek number still reads as one.
        assert_eq!(pretty_in(p, "998901234567", false), "+998 90 123 45 67");
    }

    #[test]
    fn other_countries_take_numbers_as_typed() {
        let p = ANY;
        assert_eq!(full_in(p, "+49 171 1234567").as_deref(), Some("491711234567"));
        assert_eq!(full_in(p, "0049 171 1234567").as_deref(), Some("491711234567"));
        assert_eq!(full_in(p, "(030) 123 4567").as_deref(), Some("0301234567"), "a local number as typed");
        assert_eq!(full_in(p, "12345"), None, "too short to be a number");
        assert_eq!(full_in(p, "+1234567890123456"), None, "longer than E.164 allows");
        assert_eq!(pretty_in(p, "491711234567", false), "491711234567");
        // A Uzbek number still reads as one.
        assert_eq!(pretty_in(p, "998901234567", false), "+998 90 123 45 67");
    }

    #[test]
    fn the_kits_country() {
        use crate::brand::{KIT, Kit};
        if KIT == Kit::Sultan {
            assert_eq!(plan(), TURKEY);
            assert_eq!(full("0532 123 45 67").as_deref(), Some("905321234567"));
            assert_eq!(pretty("905321234567"), "+90 532 123 45 67");
            assert_eq!(national("905321234567"), "5321234567");
            assert_eq!(tail("+90 532 123 45 67").as_deref(), Some("5321234567"));
            assert_eq!(tail("05321234567").as_deref(), Some("5321234567"));
        } else {
            assert_eq!(plan(), UZBEKISTAN);
            assert_eq!(full("90 123 45 67").as_deref(), Some("998901234567"));
            assert_eq!(pretty("998901234567"), "+998 90 123 45 67");
            assert_eq!(national("998901234567"), "901234567");
            assert_eq!(tail("+998 90 123 45 67").as_deref(), Some("901234567"));
        }
        assert_eq!(tail("12"), None);
    }
}
