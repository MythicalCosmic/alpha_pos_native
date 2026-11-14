//! What a scan (or a typed code) means at the counter, and how a USB scanner
//! burst is told apart from a person typing.
//!
//! Scanners are keyboard wedges: they "type" the code and press Enter within a
//! few milliseconds. With a Russian or Uzbek Cyrillic keyboard layout active,
//! Windows turns the scanner's `S` into `Ы`/`Қ`, so bursts are mapped back to
//! the Latin key positions before they are read.
//!
//! The rules mirror the till: `customers/services/coin_code.py` (member codes,
//! Damm check digit), `customers/views/coin_views.py` (gift codes) and
//! `base/services/phone.py` (phones).

use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scan {
    /// A Smart Coin member code, normalised: `SC` + 11 digits.
    Member(String),
    /// Looked like a member code but the check digit is wrong (a misread or a typo).
    BadMemberCode(String),
    /// A gift or Coffee Club code, normalised: `GIFT-` + 6 characters.
    Gift(String),
    /// A dialable Uzbek mobile number, canonical `998XXXXXXXXX`.
    Phone(String),
    /// Anything else.
    Unknown(String),
}

const MEMBER_PREFIX: &str = "SC";
const MEMBER_LEN: usize = 13;
const GIFT_PREFIX: &str = "GIFT-";
const GIFT_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

const DAMM: [[u8; 10]; 10] = [
    [0, 3, 1, 7, 5, 9, 8, 6, 4, 2],
    [7, 0, 9, 2, 1, 5, 4, 8, 6, 3],
    [4, 2, 0, 6, 8, 7, 1, 3, 5, 9],
    [1, 7, 5, 0, 9, 8, 3, 4, 2, 6],
    [6, 1, 2, 3, 0, 4, 5, 9, 7, 8],
    [3, 6, 7, 4, 2, 0, 9, 5, 8, 1],
    [5, 8, 6, 9, 7, 2, 0, 1, 3, 4],
    [8, 9, 4, 5, 3, 6, 2, 0, 1, 7],
    [9, 4, 3, 8, 6, 1, 7, 2, 0, 5],
    [2, 5, 8, 1, 4, 3, 6, 7, 9, 0],
];

/// True when the digits, check digit included, pass the Damm check.
pub fn damm_ok(digits: &str) -> bool {
    let mut interim = 0usize;
    for ch in digits.chars() {
        let Some(d) = ch.to_digit(10) else { return false };
        interim = DAMM[interim][d as usize] as usize;
    }
    interim == 0
}

/// Maps characters typed with a Russian or Uzbek Cyrillic layout back to the
/// Latin key in the same position. Only used for scanner bursts.
pub fn latin_key_positions(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            let upper = c.to_uppercase().next().unwrap_or(c);
            let mapped = match upper {
                'Й' => 'Q',
                'Ц' => 'W',
                'У' => 'E',
                'К' => 'R',
                'Е' => 'T',
                'Н' => 'Y',
                'Г' => 'U',
                'Ш' => 'I',
                'Щ' | 'Ў' => 'O',
                'З' => 'P',
                'Х' => '[',
                'Ъ' => ']',
                'Ф' => 'A',
                'Ы' | 'Қ' => 'S',
                'В' => 'D',
                'А' => 'F',
                'П' => 'G',
                'Р' => 'H',
                'О' => 'J',
                'Л' => 'K',
                'Д' => 'L',
                'Ж' => ';',
                'Э' => '\'',
                'Я' => 'Z',
                'Ч' => 'X',
                'С' => 'C',
                'М' => 'V',
                'И' => 'B',
                'Т' => 'N',
                'Ь' => 'M',
                'Б' => ',',
                'Ю' => '.',
                _ => return c,
            };
            if c.is_lowercase() { mapped.to_ascii_lowercase() } else { mapped }
        })
        .collect()
}

/// Uppercase and drop spaces, dashes, tabs and newlines, like the till.
pub fn normalize_member_code(raw: &str) -> String {
    raw.chars().flat_map(char::to_uppercase).filter(|c| !matches!(c, ' ' | '-' | '\t' | '\r' | '\n' | '\u{00A0}')).collect()
}

/// `998XXXXXXXXX` from any common spelling, or `None` when it is not a
/// dialable Uzbek number (the same rules as the till's `normalize_uz_phone`).
pub fn canonical_phone(raw: &str) -> Option<String> {
    let mut digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if raw.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    if let Some(rest) = digits.strip_prefix("00") {
        digits = rest.to_string();
    }
    if digits.len() == 9 {
        digits = format!("998{digits}");
    } else if digits.len() == 10 && digits.starts_with('0') {
        digits = format!("998{}", &digits[1..]);
    }
    (digits.len() == 12 && digits.starts_with("998")).then_some(digits)
}

/// Reads what was scanned or typed into the one "phone or Smart Coin code" field.
pub fn classify(raw: &str) -> Scan {
    let trimmed = raw.trim();
    let member = normalize_member_code(trimmed);
    if member.starts_with(MEMBER_PREFIX) && member.len() == MEMBER_LEN && member[2..].chars().all(|c| c.is_ascii_digit()) {
        return if damm_ok(&member[2..]) { Scan::Member(member) } else { Scan::BadMemberCode(member) };
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_uppercase).collect();
    if let Some(rest) = compact.strip_prefix("GIFT") {
        let body = rest.strip_prefix('-').unwrap_or(rest);
        if body.len() == 6 && body.chars().all(|c| GIFT_ALPHABET.contains(c)) {
            return Scan::Gift(format!("{GIFT_PREFIX}{body}"));
        }
        return Scan::Unknown(compact);
    }
    if let Some(phone) = canonical_phone(trimmed) {
        return Scan::Phone(phone);
    }
    Scan::Unknown(trimmed.to_string())
}

/// Tells a scanner burst from typing. Feed it every key; it answers `Scan`
/// on the Enter that ends a burst. The thresholds fit common USB scanners
/// (2–15 ms between keys) and stay far from human typing (100+ ms).
#[derive(Debug)]
pub struct BurstDetector {
    buf: String,
    last: Option<Instant>,
    gaps: Vec<Duration>,
    max_gap: Duration,
    min_len: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyVerdict {
    /// An ordinary key: let it through.
    Pass,
    /// The Enter that completed a burst; swallow it and handle the code.
    Scan(String),
}

impl Default for BurstDetector {
    fn default() -> Self {
        Self::new(Duration::from_millis(60), 6)
    }
}

impl BurstDetector {
    pub fn new(max_gap: Duration, min_len: usize) -> Self {
        Self { buf: String::new(), last: None, gaps: Vec::new(), max_gap, min_len }
    }

    /// The characters of the burst in progress (to undo them in a text field).
    pub fn pending(&self) -> &str {
        &self.buf
    }

    pub fn key(&mut self, text: &str, at: Instant) -> KeyVerdict {
        let gap = self.last.map(|l| at.saturating_duration_since(l));
        self.last = Some(at);
        if gap.is_some_and(|g| g > self.max_gap) {
            self.buf.clear();
            self.gaps.clear();
        }
        if text == "\n" || text == "\r" {
            let quick = !self.gaps.is_empty() && self.gaps.iter().all(|g| *g <= self.max_gap);
            let enter_quick = gap.is_some_and(|g| g <= self.max_gap * 2);
            let result = if self.buf.chars().count() >= self.min_len && quick && enter_quick {
                KeyVerdict::Scan(latin_key_positions(&self.buf))
            } else {
                KeyVerdict::Pass
            };
            self.buf.clear();
            self.gaps.clear();
            return result;
        }
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        if printable.is_empty() {
            return KeyVerdict::Pass;
        }
        if !self.buf.is_empty()
            && let Some(g) = gap
        {
            self.gaps.push(g);
        }
        self.buf.push_str(&printable);
        KeyVerdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A real-looking member code: body "1462203371" + Damm digit.
    fn member_code() -> String {
        let body = "1462203371";
        let mut interim = 0usize;
        for ch in body.chars() {
            interim = DAMM[interim][ch.to_digit(10).unwrap() as usize] as usize;
        }
        format!("SC{body}{interim}")
    }

    #[test]
    fn reads_member_codes_like_the_till() {
        let code = member_code();
        assert_eq!(classify(&code), Scan::Member(code.clone()));
        let spaced = format!("sc {} {} {}", &code[2..6], &code[6..10], &code[10..]);
        assert_eq!(classify(&spaced), Scan::Member(code.clone()));
        // One wrong digit is caught before asking the server.
        let mut typo = code.clone().into_bytes();
        typo[5] = if typo[5] == b'9' { b'0' } else { typo[5] + 1 };
        let typo = String::from_utf8(typo).unwrap();
        assert_eq!(classify(&typo), Scan::BadMemberCode(typo.clone()));
    }

    #[test]
    fn reads_gift_codes() {
        assert_eq!(classify("GIFT-7KQ2PZ"), Scan::Gift("GIFT-7KQ2PZ".into()));
        assert_eq!(classify(" gift-7kq2pz "), Scan::Gift("GIFT-7KQ2PZ".into()));
        assert_eq!(classify("GIFT7KQ2PZ"), Scan::Gift("GIFT-7KQ2PZ".into()));
        // 0, O, 1 and I are not in the gift alphabet.
        assert!(matches!(classify("GIFT-0KQ2PZ"), Scan::Unknown(_)));
    }

    #[test]
    fn reads_phones_like_the_till() {
        for raw in ["+998 90 123-45-67", "998901234567", "90 123 45 67", "0 90 123 45 67", "00998901234567"] {
            assert_eq!(classify(raw), Scan::Phone("998901234567".into()), "{raw}");
        }
        assert!(matches!(classify("12345"), Scan::Unknown(_)));
        assert!(matches!(classify("burger"), Scan::Unknown(_)));
    }

    #[test]
    fn undoes_cyrillic_keyboard_layouts() {
        // "SC14622033711" typed by a scanner on the Russian layout.
        assert_eq!(latin_key_positions("ЫС14622033711"), "SC14622033711");
        // Uzbek Cyrillic layout puts Қ on the S key.
        assert_eq!(latin_key_positions("ҚС1"), "SC1");
        // "GIFT-7KQ2PZ" on the Russian layout.
        assert_eq!(latin_key_positions("ПШАЕ-7ЛЙ2ЗЯ"), "GIFT-7KQ2PZ");
        assert_eq!(latin_key_positions("abc-123"), "abc-123");
    }

    #[test]
    fn tells_a_scanner_burst_from_typing() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut d = BurstDetector::default();
        let code = "ЫС14622033711";
        let mut t = 0;
        for ch in code.chars() {
            assert_eq!(d.key(&ch.to_string(), ms(t)), KeyVerdict::Pass);
            t += 8;
        }
        assert_eq!(d.key("\n", ms(t)), KeyVerdict::Scan("SC14622033711".into()));

        // A person typing a phone and pressing Enter is not a scan.
        let mut t = 1_000;
        for ch in "901234567".chars() {
            assert_eq!(d.key(&ch.to_string(), ms(t)), KeyVerdict::Pass);
            t += 140;
        }
        assert_eq!(d.key("\n", ms(t)), KeyVerdict::Pass);

        // Too short to be a code.
        let mut t = 5_000;
        for ch in "12".chars() {
            d.key(&ch.to_string(), ms(t));
            t += 5;
        }
        assert_eq!(d.key("\n", ms(t)), KeyVerdict::Pass);
    }
}
