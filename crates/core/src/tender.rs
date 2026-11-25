//! Taking the money: tender lines, the amount being typed, cash change and
//! the rules the till enforces at `/orders/<id>/pay` (the lines must cover
//! the total; only cash may be more than what is due).

use crate::money::Money;

pub const CASH: &str = "CASH";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenderLine {
    pub method: String,
    pub amount: Money,
}

#[derive(Debug, Clone)]
pub struct Checkout {
    pub total: Money,
    /// Lines already set aside in a split payment.
    pub lines: Vec<TenderLine>,
    /// The method being entered now.
    pub method: String,
    /// What the cashier typed; `None` shows (and pays) what is left.
    pub entry: Option<Money>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    /// A card or Payme amount larger than what is due.
    CardOverpay,
    /// Not enough to cover the bill.
    Short(Money),
}

/// "10", "12.5", "12,25 %" → hundredths of a percent (1000, 1250, 1225).
/// `None` for anything the till refuses: above 100 % or more than two
/// decimals.
pub fn parse_percent(text: &str) -> Option<u32> {
    let t = text.trim().trim_end_matches('%').trim().replace(',', ".");
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if (whole.is_empty() && frac.is_empty()) || !digits(whole) || !digits(frac) || frac.len() > 2 || whole.len() > 3 {
        return None;
    }
    let w: u32 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let f: u32 = format!("{frac:0<2}").parse().ok()?;
    let v = w * 100 + f;
    (v <= 10_000).then_some(v)
}

/// The percent as the till takes it and people read it: "10", "12.5", "12.25".
pub fn percent_text(x100: u32) -> String {
    let (w, f) = (x100 / 100, x100 % 100);
    match f {
        0 => w.to_string(),
        f if f % 10 == 0 => format!("{w}.{}", f / 10),
        f => format!("{w}.{f:02}"),
    }
}

impl Checkout {
    pub fn new(total: Money, method: &str) -> Checkout {
        Checkout { total, lines: Vec::new(), method: method.to_string(), entry: None }
    }

    /// A discount changed the bill: start over on the new total.
    pub fn retotal(&mut self, total: Money) {
        self.total = total;
        self.lines.clear();
        self.entry = None;
    }

    pub fn set_aside(&self) -> Money {
        self.lines.iter().map(|l| l.amount).sum()
    }

    pub fn remaining(&self) -> Money {
        let left = self.total - self.set_aside();
        if left < Money::ZERO { Money::ZERO } else { left }
    }

    /// The amount of the line being entered.
    pub fn current(&self) -> Money {
        self.entry.unwrap_or_else(|| self.remaining())
    }

    pub fn is_cash(&self) -> bool {
        self.method == CASH
    }

    pub fn change(&self) -> Money {
        let over = self.current() - self.remaining();
        if self.is_cash() && over > Money::ZERO { over } else { Money::ZERO }
    }

    pub fn problem(&self) -> Option<Problem> {
        let current = self.current();
        if !self.is_cash() && current > self.remaining() {
            return Some(Problem::CardOverpay);
        }
        let short = self.total - self.set_aside() - current;
        (short > Money::ZERO).then_some(Problem::Short(short))
    }

    pub fn can_confirm(&self) -> bool {
        self.problem().is_none()
    }

    /// The lines sent to the till: the set-aside ones plus the current one.
    pub fn tenders(&self) -> Vec<TenderLine> {
        let mut lines = self.lines.clone();
        let current = self.current();
        if current > Money::ZERO {
            match lines.iter_mut().find(|l| l.method == self.method) {
                Some(l) => l.amount += current,
                None => lines.push(TenderLine { method: self.method.clone(), amount: current }),
            }
        }
        lines
    }

    pub fn pick(&mut self, method: &str) {
        self.method = method.to_string();
        self.entry = None;
    }

    /// The keypad: digits, "000" and "back". The first key after a reset
    /// replaces the shown amount, like a calculator.
    pub fn key(&mut self, key: &str) {
        let sum = self.entry.map_or(0, |m| m.tiyin() / 100);
        let next = match key {
            "back" => sum / 10,
            "000" => sum.saturating_mul(1_000),
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => sum.saturating_mul(10) + (d.as_bytes()[0] - b'0') as i64,
            _ => return,
        };
        // Nobody pays a billion at a burger counter: ignore runaway typing.
        if next > 99_999_999 {
            return;
        }
        self.entry = if key == "back" && next == 0 { None } else { Some(Money::from_sum(next)) };
    }

    /// Sets the current line aside and starts the next one on what is left.
    /// Only a part of the bill can be set aside.
    pub fn split(&mut self) -> bool {
        let current = self.current();
        if current <= Money::ZERO || current >= self.remaining() {
            return false;
        }
        match self.lines.iter_mut().find(|l| l.method == self.method) {
            Some(l) => l.amount += current,
            None => self.lines.push(TenderLine { method: self.method.clone(), amount: current }),
        }
        self.entry = None;
        true
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.lines.len() {
            self.lines.remove(index);
            self.entry = None;
        }
    }

    /// Exact, then the next round notes a customer is likely to hand over.
    pub fn quick_amounts(&self) -> Vec<Money> {
        self.quick_amounts_with(&[])
    }

    /// Exact, then the amounts the cafe set (so'm) that cover the bill, or
    /// the next round notes when none are set. Four at most.
    pub fn quick_amounts_with(&self, set: &[i64]) -> Vec<Money> {
        if !self.is_cash() {
            return Vec::new();
        }
        let due = self.remaining().tiyin() / 100;
        if due <= 0 {
            return Vec::new();
        }
        let mut out = vec![due];
        if set.iter().any(|a| *a > 0) {
            let mut above: Vec<i64> = set.iter().copied().filter(|a| *a > due).collect();
            above.sort_unstable();
            above.dedup();
            out.extend(above.into_iter().take(3));
        } else {
            for step in [5_000, 10_000, 50_000, 100_000, 200_000] {
                let up = (due + step - 1) / step * step;
                if up > due && !out.contains(&up) {
                    out.push(up);
                }
                if out.len() == 4 {
                    break;
                }
            }
        }
        out.into_iter().map(Money::from_sum).collect()
    }

    pub fn set_entry(&mut self, amount: Money) {
        self.entry = Some(amount);
    }

    /// A method tapped, as on Smart POS's calculator: a typed amount smaller
    /// than what is left becomes a part paid that way (Uzcard 50 000, then the
    /// rest in cash); otherwise the method takes what is left, or the typed
    /// amount when it covers it (cash above it is change).
    pub fn tap(&mut self, method: &str) {
        match self.entry {
            Some(amount) if amount > Money::ZERO && amount < self.remaining() => {
                match self.lines.iter_mut().find(|l| l.method == method) {
                    Some(l) => l.amount += amount,
                    None => self.lines.push(TenderLine { method: method.to_string(), amount }),
                }
                self.method = method.to_string();
                self.entry = None;
            }
            Some(amount) if amount > Money::ZERO => self.method = method.to_string(),
            _ => self.pick(method),
        }
    }

    /// Still to pay after the parts and the typed amount (0 when covered).
    pub fn left(&self) -> Money {
        let left = self.remaining() - self.current();
        if left > Money::ZERO { left } else { Money::ZERO }
    }
}

#[cfg(test)]
mod tap_tests {
    use super::*;

    fn sum(v: i64) -> Money {
        Money::from_sum(v)
    }

    #[test]
    fn mixed_payment_like_smart_pos() {
        // 150 000: 50 000 by Uzcard, then the customer hands 200 000 cash.
        let mut c = Checkout::new(sum(150_000), CASH);
        for k in ["5", "0", "000"] {
            c.key(k);
        }
        c.tap("UZCARD");
        assert_eq!(c.lines, vec![TenderLine { method: "UZCARD".into(), amount: sum(50_000) }]);
        assert_eq!(c.remaining(), sum(100_000));
        c.tap(CASH);
        assert_eq!(c.current(), sum(100_000));
        for k in ["2", "0", "0", "000"] {
            c.key(k);
        }
        assert_eq!(c.change(), sum(100_000));
        assert!(c.can_confirm());
        assert_eq!(
            c.tenders(),
            vec![TenderLine { method: "UZCARD".into(), amount: sum(50_000) }, TenderLine { method: CASH.into(), amount: sum(200_000) }]
        );
    }

    #[test]
    fn a_typed_part_leaves_the_rest_to_pay() {
        let mut c = Checkout::new(sum(80_000), CASH);
        c.set_entry(sum(30_000));
        assert_eq!(c.left(), sum(50_000));
        assert!(!c.can_confirm());
        c.tap("HUMO");
        assert_eq!(c.left(), Money::ZERO);
        assert_eq!(c.remaining(), sum(50_000));
        // A card cannot take more than is left.
        c.set_entry(sum(60_000));
        c.tap("UZCARD");
        assert_eq!(c.problem(), Some(Problem::CardOverpay));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(v: i64) -> Money {
        Money::from_sum(v)
    }

    #[test]
    fn cash_change_and_exact_card() {
        let mut c = Checkout::new(sum(73_000), CASH);
        assert_eq!(c.current(), sum(73_000));
        assert!(c.can_confirm());
        for k in ["1", "0", "0", "000"] {
            c.key(k);
        }
        assert_eq!(c.current(), sum(100_000));
        assert_eq!(c.change(), sum(27_000));
        assert_eq!(c.tenders(), vec![TenderLine { method: CASH.into(), amount: sum(100_000) }]);
        c.pick("UZCARD");
        assert_eq!(c.current(), sum(73_000), "a card starts on the exact amount");
        c.key("9");
        c.key("0");
        c.key("000");
        assert_eq!(c.problem(), Some(Problem::CardOverpay));
        assert!(!c.can_confirm());
    }

    #[test]
    fn short_payments_are_refused() {
        let mut c = Checkout::new(sum(73_000), CASH);
        c.key("5");
        c.key("000");
        assert_eq!(c.problem(), Some(Problem::Short(sum(68_000))));
        c.key("back");
        c.key("back");
        c.key("back");
        c.key("back");
        assert_eq!(c.entry, None, "clearing everything goes back to the full amount");
        assert!(c.can_confirm());
    }

    #[test]
    fn split_between_cash_and_card() {
        let mut c = Checkout::new(sum(73_000), CASH);
        c.key("2");
        c.key("0");
        c.key("000");
        assert!(c.split());
        assert_eq!(c.remaining(), sum(53_000));
        c.pick("HUMO");
        assert_eq!(c.current(), sum(53_000));
        assert!(c.can_confirm());
        assert_eq!(c.tenders(), vec![TenderLine { method: CASH.into(), amount: sum(20_000) }, TenderLine { method: "HUMO".into(), amount: sum(53_000) }]);
        // The whole bill cannot be "set aside".
        assert!(!c.split());
        c.remove(0);
        assert_eq!(c.remaining(), sum(73_000));
    }

    #[test]
    fn quick_amounts_can_be_set_by_the_cafe() {
        let c = Checkout::new(sum(73_000), CASH);
        assert_eq!(c.quick_amounts_with(&[200_000, 50_000, 100_000, 100_000]), vec![sum(73_000), sum(100_000), sum(200_000)]);
        // None big enough: the exact amount alone.
        assert_eq!(c.quick_amounts_with(&[10_000, 20_000]), vec![sum(73_000)]);
        // Nothing set: the round notes.
        assert_eq!(c.quick_amounts_with(&[]), c.quick_amounts());
    }

    #[test]
    fn quick_amounts_are_the_notes_people_hand_over() {
        let c = Checkout::new(sum(73_000), CASH);
        assert_eq!(c.quick_amounts(), vec![sum(73_000), sum(75_000), sum(80_000), sum(100_000)]);
        let round = Checkout::new(sum(50_000), CASH);
        assert_eq!(round.quick_amounts(), vec![sum(50_000), sum(100_000), sum(200_000)]);
        let card = Checkout::new(sum(50_000), "UZCARD");
        assert!(card.quick_amounts().is_empty());
    }

    #[test]
    fn percents_read_as_the_till_wants_them() {
        assert_eq!(parse_percent("10"), Some(1_000));
        assert_eq!(parse_percent(" 12,5 % "), Some(1_250));
        assert_eq!(parse_percent("12.25"), Some(1_225));
        assert_eq!(parse_percent(".5"), Some(50));
        assert_eq!(parse_percent("100"), Some(10_000));
        assert_eq!(parse_percent("100.01"), None);
        assert_eq!(parse_percent("1.234"), None);
        assert_eq!(parse_percent("-5"), None);
        assert_eq!(parse_percent(""), None);
        assert_eq!(parse_percent("abc"), None);
        assert_eq!(percent_text(1_000), "10");
        assert_eq!(percent_text(1_250), "12.5");
        assert_eq!(percent_text(1_225), "12.25");
        assert_eq!(percent_text(5), "0.05");
    }
}
