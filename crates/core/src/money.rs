//! Money as an exact integer count of tiyin (1/100 so'm, or kuruş: 1/100 of
//! a lira). The till sends decimal strings such as "25000.00"; floats are
//! never used, so totals match the server to the tiyin.

use std::fmt;
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};
use std::sync::RwLock;

/// The cafe's money, where no screen language is at hand (the owner's
/// Telegram reports): its code, the word after an amount, and whether its
/// hundredths are shown. So'm by default, shown whole; a cafe's build sets
/// its own once at start-up (`set_currency`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Currency {
    /// ISO 4217: "UZS", "TRY".
    pub code: &'static str,
    /// After an amount: "so‘m", "TL".
    pub word: &'static str,
    /// Hundredths are real money and shown ("7,50" lira); so'm read whole.
    pub cents: bool,
    /// The word goes before the amount ("$12,50"), not after it ("12,50 TL").
    pub before: bool,
}

/// The Uzbek so'm (the default): totals read in whole so'm.
pub const UZS: Currency = Currency { code: "UZS", word: "so‘m", cents: false, before: false };
/// The Turkish lira: kuruş are shown ("7,50 TL").
pub const TRY: Currency = Currency { code: "TRY", word: "TL", cents: true, before: false };

impl Currency {
    /// An amount with this money's word: "125 000 so‘m", "7,50 TL", "$7,50",
    /// "Fr. 7,50" (a word of letters keeps a space from the amount).
    pub fn place(&self, amount: &str) -> String {
        place_word(amount, self.word, self.before)
    }
}

/// `amount` with `word` before or after it (see `Currency::place`).
pub fn place_word(amount: &str, word: &str, before: bool) -> String {
    if word.is_empty() {
        return amount.to_string();
    }
    if !before {
        return format!("{amount} {word}");
    }
    // "$7", "€7", "₺7"; "US$ 7" would read as one word without the space.
    let tight = word.chars().count() == 1 && !word.chars().any(char::is_alphanumeric);
    if tight { format!("{word}{amount}") } else { format!("{word} {amount}") }
}

static CURRENCY: RwLock<Currency> = RwLock::new(UZS);

/// Sets the cafe's money (once, at start-up).
pub fn set_currency(currency: Currency) {
    if let Ok(mut c) = CURRENCY.write() {
        *c = currency;
    }
}

/// The cafe's money.
pub fn currency() -> Currency {
    CURRENCY.read().map(|c| *c).unwrap_or(UZS)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Money(pub i64);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not an amount of money: {0:?}")]
pub struct BadAmount(pub String);

impl Money {
    pub const ZERO: Money = Money(0);

    pub const fn from_sum(sum: i64) -> Money {
        Money(sum * 100)
    }

    pub const fn tiyin(self) -> i64 {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Parses "25000", "25000.5", "25000.00", "-1 500,25" or a JSON number.
    pub fn parse(text: &str) -> Result<Money, BadAmount> {
        let bad = || BadAmount(text.to_string());
        let cleaned: String =
            text.trim().chars().filter(|c| !matches!(c, ' ' | '\u{00A0}' | '\u{202F}' | '_')).map(|c| if c == ',' { '.' } else { c }).collect();
        let (negative, digits) = match cleaned.strip_prefix('-').or_else(|| cleaned.strip_prefix('−')) {
            Some(rest) => (true, rest),
            None => (false, cleaned.as_str()),
        };
        if digits.is_empty() {
            return Err(bad());
        }
        let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if whole.is_empty() && frac.is_empty() {
            return Err(bad());
        }
        if !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        let whole: i64 = if whole.is_empty() { 0 } else { whole.parse().map_err(|_| bad())? };
        // Round half up to the tiyin, like the server's ROUND_HALF_UP.
        let mut frac_digits = frac.chars().map(|c| c as i64 - '0' as i64);
        let first = frac_digits.next().unwrap_or(0);
        let second = frac_digits.next().unwrap_or(0);
        let third = frac_digits.next().unwrap_or(0);
        let mut cents = first * 10 + second;
        if third >= 5 {
            cents += 1;
        }
        let total = whole.checked_mul(100).and_then(|w| w.checked_add(cents)).ok_or_else(bad)?;
        Ok(Money(if negative { -total } else { total }))
    }

    /// The exact wire form the till expects: "25000.00".
    pub fn to_wire(self) -> String {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        format!("{sign}{}.{:02}", abs / 100, abs % 100)
    }

    /// Display form: "125 000" (no-break spaces), "1 250,50" when there are tiyin.
    pub fn display(self) -> String {
        let abs = self.0.unsigned_abs();
        let whole = (abs / 100).to_string();
        let mut out = String::with_capacity(whole.len() + 4);
        if self.0 < 0 {
            out.push('−');
        }
        for (i, ch) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i).is_multiple_of(3) {
                out.push('\u{00A0}');
            }
            out.push(ch);
        }
        if !abs.is_multiple_of(100) {
            out.push_str(&format!(",{:02}", abs % 100));
        }
        out
    }

    /// Rounded to a whole so'm (or lira), half up: an average can carry tiyin.
    pub fn whole(self) -> Money {
        let t = self.0;
        Money::from_sum(if t >= 0 { (t + 50) / 100 } else { (t - 50) / 100 })
    }

    /// The bill after a pay-time percentage discount, exactly as the server
    /// computes it: `round_half_up(total × (1 − pct/100))` to a whole so'm
    /// (`customers/services/order_service.py`, pay). `pct_x100` is the percent
    /// in hundredths (7 % = 700, 12.5 % = 1250), the server allows 2 decimals.
    pub fn after_discount(self, pct_x100: u32) -> Money {
        if pct_x100 == 0 {
            return self;
        }
        let keep = 10_000i128 - pct_x100.min(10_000) as i128;
        let num = self.0 as i128 * keep; // tiyin × 10_000
        let den = 1_000_000i128; // to whole so'm
        let whole = if num >= 0 { (num + den / 2) / den } else { (num - den / 2) / den };
        Money(whole as i64 * 100)
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display())
    }
}

impl Add for Money {
    type Output = Money;
    fn add(self, rhs: Money) -> Money {
        Money(self.0 + rhs.0)
    }
}
impl AddAssign for Money {
    fn add_assign(&mut self, rhs: Money) {
        self.0 += rhs.0;
    }
}
impl Sub for Money {
    type Output = Money;
    fn sub(self, rhs: Money) -> Money {
        Money(self.0 - rhs.0)
    }
}
impl SubAssign for Money {
    fn sub_assign(&mut self, rhs: Money) {
        self.0 -= rhs.0;
    }
}
impl Neg for Money {
    type Output = Money;
    fn neg(self) -> Money {
        Money(-self.0)
    }
}
impl Mul<i64> for Money {
    type Output = Money;
    fn mul(self, rhs: i64) -> Money {
        Money(self.0 * rhs)
    }
}
impl std::iter::Sum for Money {
    fn sum<I: Iterator<Item = Money>>(iter: I) -> Money {
        iter.fold(Money::ZERO, |a, b| a + b)
    }
}

impl serde::Serialize for Money {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_wire())
    }
}

impl<'de> serde::Deserialize<'de> for Money {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Money, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = Money;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an amount as a string or number")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Money, E> {
                Money::parse(v).map_err(E::custom)
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Money, E> {
                Ok(Money::from_sum(v))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Money, E> {
                Ok(Money::from_sum(v as i64))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Money, E> {
                Money::parse(&format!("{v:.2}")).map_err(E::custom)
            }
        }
        d.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_the_till_sends() {
        assert_eq!(Money::parse("25000.00"), Ok(Money(2_500_000)));
        assert_eq!(Money::parse("25000"), Ok(Money(2_500_000)));
        assert_eq!(Money::parse("0.5"), Ok(Money(50)));
        assert_eq!(Money::parse("-1 500,25"), Ok(Money(-150_025)));
        assert_eq!(Money::parse("12.345"), Ok(Money(1_235)));
        assert_eq!(Money::parse("12.344"), Ok(Money(1_234)));
        assert!(Money::parse("").is_err());
        assert!(Money::parse("abc").is_err());
        assert!(Money::parse("1.2.3").is_err());
    }

    #[test]
    fn wire_and_display_forms() {
        assert_eq!(Money(2_500_000).to_wire(), "25000.00");
        assert_eq!(Money(-50).to_wire(), "-0.50");
        assert_eq!(Money(12_500_000).display(), "125\u{a0}000");
        assert_eq!(Money(125_050).display(), "1\u{a0}250,50");
        assert_eq!(Money(-600_000).display(), "−6\u{a0}000");
        assert_eq!(Money::ZERO.display(), "0");
        // Lira and kuruş: a comma before the kuruş, whole amounts as they are.
        assert_eq!(Money(750).display(), "7,50");
        assert_eq!(Money(2_500).display(), "25");
        assert_eq!(Money(-1_205).display(), "−12,05");
    }

    #[test]
    fn whole_rounds_half_up() {
        assert_eq!(Money(12_350).whole(), Money::from_sum(124));
        assert_eq!(Money(12_349).whole(), Money::from_sum(123));
        assert_eq!(Money(-12_350).whole(), Money::from_sum(-124));
        assert_eq!(Money::from_sum(25).whole(), Money::from_sum(25));
    }

    #[test]
    fn the_word_goes_where_the_money_puts_it() {
        assert_eq!(UZS.place("125\u{a0}000"), "125\u{a0}000 so‘m");
        assert_eq!(TRY.place("7,50"), "7,50 TL");
        let usd = Currency { code: "USD", word: "$", cents: true, before: true };
        assert_eq!(usd.place("7,50"), "$7,50");
        assert_eq!(place_word("7,50", "Fr.", true), "Fr. 7,50");
        assert_eq!(place_word("7,50", "", false), "7,50");
    }

    #[test]
    fn the_cafes_money_is_so_m_unless_set() {
        // Unit tests never set it (it is process-wide): the default stands.
        assert_eq!(currency(), UZS);
        assert!(!UZS.cents && TRY.cents);
        assert_eq!(TRY.word, "TL");
    }

    #[test]
    fn discount_rounds_like_the_server() {
        // 250 × 0.93 = 232.5 -> 233 (the old client got 232 and the card
        // payment was refused).
        assert_eq!(Money::from_sum(250).after_discount(700), Money::from_sum(233));
        assert_eq!(Money::from_sum(148_000).after_discount(1_000), Money::from_sum(133_200));
        assert_eq!(Money::from_sum(36_000).after_discount(1_250), Money::from_sum(31_500));
        assert_eq!(Money(2_500_050).after_discount(0), Money(2_500_050));
        assert_eq!(Money::from_sum(500).after_discount(10_000), Money::ZERO);
    }

    #[test]
    fn serde_round_trip() {
        let m: Money = serde_json::from_str("\"36000.00\"").unwrap();
        assert_eq!(m, Money::from_sum(36_000));
        let n: Money = serde_json::from_str("36000").unwrap();
        assert_eq!(n, m);
        assert_eq!(serde_json::to_string(&m).unwrap(), "\"36000.00\"");
    }
}
