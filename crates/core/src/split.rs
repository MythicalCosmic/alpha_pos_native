//! Splitting one bill between guests, as Square and Toast do: evenly ("two
//! people, half each"), or by who had which dish. The order is still settled
//! on the till by one payment: each guest's share becomes a tender line in
//! that guest's method, and lines of the same method are added together.
//!
//! Shares are whole so'm and always add up to the bill exactly: the odd so'm
//! go to the first guests (evenly) or to the guest with the biggest share (by
//! dishes).

use crate::money::Money;
use crate::tender::{CASH, TenderLine};

const SUM: i64 = 100; // tiyin in a so'm

/// `due` in `n` shares of whole so'm; the first guests take the odd so'm.
/// A bill with tiyin leaves them on the last share.
pub fn even(due: Money, n: usize) -> Vec<Money> {
    let n = n.max(1) as i64;
    let total = due.tiyin().max(0);
    let whole = total / SUM;
    let tiyin = total % SUM;
    let (base, odd) = (whole / n, whole % n);
    let mut shares: Vec<Money> = (0..n).map(|i| Money((base + i64::from(i < odd)) * SUM)).collect();
    if let Some(last) = shares.last_mut() {
        last.0 += tiyin;
    }
    shares
}

/// Shares of `due` for guests who had dishes worth `owned` (list prices).
/// Discounts on the bill are shared in proportion; whatever rounding leaves
/// goes to the guest with the biggest share. Guests who had nothing pay 0.
pub fn by_dishes(due: Money, owned: &[Money]) -> Vec<Money> {
    let listed: i64 = owned.iter().map(|m| m.tiyin().max(0)).sum();
    if listed == 0 {
        return even(due, owned.len());
    }
    let total = due.tiyin().max(0);
    // Each share to whole so'm, in proportion (i128: no overflow).
    let mut shares: Vec<i64> = owned.iter().map(|m| ((total as i128 * m.tiyin().max(0) as i128 / listed as i128) as i64 / SUM) * SUM).collect();
    let left = total - shares.iter().sum::<i64>();
    if let Some((i, _)) = shares.iter().enumerate().max_by_key(|(_, s)| **s) {
        shares[i] += left;
    }
    shares.into_iter().map(Money).collect()
}

/// One guest's part of a split bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    /// What this guest owes.
    pub share: Money,
    /// How they paid ("CASH", "UZCARD" …); empty until they have.
    pub method: String,
    /// Cash handed over (change comes back); for a card, the share.
    pub received: Money,
    pub paid: bool,
}

impl Guest {
    pub fn new(share: Money) -> Guest {
        Guest { share, method: String::new(), received: Money::ZERO, paid: false }
    }

    /// The change this guest gets back (cash only).
    pub fn change(&self) -> Money {
        if self.paid && self.method == CASH && self.received > self.share { self.received - self.share } else { Money::ZERO }
    }
}

/// The tender lines the till gets: one per method. Cash counts what was
/// handed over (the till works out the change); other methods count the
/// shares. Guests who owe nothing add nothing.
pub fn tenders(guests: &[Guest]) -> Vec<TenderLine> {
    let mut lines: Vec<TenderLine> = Vec::new();
    for g in guests.iter().filter(|g| g.paid && g.share > Money::ZERO) {
        let amount = if g.method == CASH { g.received.max(g.share) } else { g.share };
        match lines.iter_mut().find(|l| l.method == g.method) {
            Some(l) => l.amount += amount,
            None => lines.push(TenderLine { method: g.method.clone(), amount }),
        }
    }
    lines
}

/// All change to hand back, across the guests who paid cash.
pub fn change(guests: &[Guest]) -> Money {
    guests.iter().map(Guest::change).sum()
}

/// Whether every guest who owes something has paid.
pub fn settled(guests: &[Guest]) -> bool {
    !guests.is_empty() && guests.iter().all(|g| g.paid || g.share.is_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(v: i64) -> Money {
        Money::from_sum(v)
    }

    #[test]
    fn even_shares_add_up_to_the_bill() {
        assert_eq!(even(sum(77_000), 2), vec![sum(38_500), sum(38_500)]);
        assert_eq!(even(sum(100_000), 3), vec![sum(33_334), sum(33_333), sum(33_333)]);
        for n in 1..=8 {
            for due in [1_000, 77_000, 99_999, 148_000] {
                assert_eq!(even(sum(due), n).into_iter().sum::<Money>(), sum(due), "{due} in {n}");
            }
        }
        // Tiyin stay on the last share.
        assert_eq!(even(Money(7_700_050), 2), vec![sum(38_500), Money(3_850_050)]);
    }

    #[test]
    fn shares_by_dishes_spread_the_discount() {
        // A burger (36 000) and a cola (9 000) for one, a burger for the other,
        // 10 % off the bill (81 000 → 72 900).
        let shares = by_dishes(sum(72_900), &[sum(45_000), sum(36_000)]);
        assert_eq!(shares.iter().copied().sum::<Money>(), sum(72_900));
        assert_eq!(shares, vec![sum(40_500), sum(32_400)]);
        // Nothing assigned: evenly.
        assert_eq!(by_dishes(sum(10_000), &[Money::ZERO, Money::ZERO]), vec![sum(5_000), sum(5_000)]);
        // Rounding goes to the biggest share.
        let s = by_dishes(sum(10_000), &[sum(1), sum(1), sum(1)]);
        assert_eq!(s.iter().copied().sum::<Money>(), sum(10_000));
    }

    #[test]
    fn tenders_merge_methods_and_count_cash_handed_over() {
        let mut a = Guest::new(sum(38_500));
        a.method = CASH.into();
        a.received = sum(50_000);
        a.paid = true;
        let mut b = Guest::new(sum(38_500));
        b.method = "UZCARD".into();
        b.received = sum(38_500);
        b.paid = true;
        let mut c = Guest::new(sum(10_000));
        c.method = CASH.into();
        c.received = sum(10_000);
        c.paid = true;
        let guests = vec![a, b, c];
        assert!(settled(&guests));
        assert_eq!(
            tenders(&guests),
            vec![TenderLine { method: CASH.into(), amount: sum(60_000) }, TenderLine { method: "UZCARD".into(), amount: sum(38_500) }]
        );
        assert_eq!(change(&guests), sum(11_500));
        let unpaid = vec![Guest::new(sum(5_000)), Guest::new(Money::ZERO)];
        assert!(!settled(&unpaid));
    }
}
