//! Till timestamps ("2026-11-11T12:40:05.123456+05:00") as Unix seconds, and
//! the short forms the screens and receipts show. Tashkent has no daylight
//! saving, so local time is plain UTC+5 and needs no time-zone database.

/// Tashkent's offset from UTC, in seconds.
pub const TASHKENT: i64 = 5 * 3600;

/// Now, in Unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Parses an ISO 8601 / RFC 3339 date-time ("Z" or "+05:00"; a time with no
/// offset is read as Tashkent time). Fractions of a second are dropped.
pub fn parse(text: &str) -> Option<i64> {
    let s = text.trim();
    let (date, rest) = s.split_at(s.find(['T', ' '])?);
    let rest = &rest[1..];
    let mut d = date.split('-');
    let (y, m, day) = (d.next()?.parse::<i64>().ok()?, d.next()?.parse::<i64>().ok()?, d.next()?.parse::<i64>().ok()?);
    // The clock part ends where the offset starts.
    let cut = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(cut);
    let mut c = clock.split(':');
    let h = c.next()?.parse::<i64>().ok()?;
    let min = c.next()?.parse::<i64>().ok()?;
    let sec = c.next().map_or(Some(0.0), |v| v.parse::<f64>().ok())? as i64;
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || min > 59 || sec > 60 {
        return None;
    }
    let offset = match zone.chars().next() {
        None => TASHKENT,
        Some('Z' | 'z') => 0,
        Some(sign) => {
            let digits: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
            if digits.len() < 2 {
                return None;
            }
            let oh: i64 = digits[..2].parse().ok()?;
            let om: i64 = digits.get(2..4).map_or(Some(0), |v| v.parse().ok())?;
            let secs = oh * 3600 + om * 60;
            if sign == '-' { -secs } else { secs }
        }
    };
    Some(days_from_civil(y, m, day) * 86_400 + h * 3600 + min * 60 + sec - offset)
}

/// "12:40", Tashkent time.
pub fn hm(unix: i64) -> String {
    let t = (unix + TASHKENT).rem_euclid(86_400);
    format!("{:02}:{:02}", t / 3600, (t / 60) % 60)
}

/// "11.11.2026", Tashkent date.
pub fn dmy(unix: i64) -> String {
    let (y, m, d) = civil_from_days((unix + TASHKENT).div_euclid(86_400));
    format!("{d:02}.{m:02}.{y}")
}

/// "2026-11-11 12:40:05", Tashkent time (log lines, file names).
pub fn stamp(unix: i64) -> String {
    let local = unix + TASHKENT;
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let t = local.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
}

/// Whole minutes from `unix` to now (0 for the future).
pub fn minutes_ago(unix: i64) -> i64 {
    ((now() - unix) / 60).max(0)
}

/// When the working day that `unix` falls in began: `hour` o'clock Tashkent
/// time, the day before when it is earlier than that (a night shift's 01:00
/// still belongs to the evening before).
pub fn day_start(unix: i64, hour: i64) -> i64 {
    let local = unix + TASHKENT;
    let mut start = local.div_euclid(86_400) * 86_400 + hour * 3600;
    if local < start {
        start -= 86_400;
    }
    start - TASHKENT
}

/// Whether two instants fall on the same Tashkent day.
pub fn same_day(a: i64, b: i64) -> bool {
    (a + TASHKENT).div_euclid(86_400) == (b + TASHKENT).div_euclid(86_400)
}

// Howard Hinnant's civil-date algorithms (proleptic Gregorian calendar).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_shapes_the_till_writes() {
        let utc = parse("2026-11-11T07:40:05Z").unwrap();
        assert_eq!(parse("2026-11-11T12:40:05+05:00"), Some(utc));
        assert_eq!(parse("2026-11-11T12:40:05.123456+05:00"), Some(utc));
        assert_eq!(parse("2026-11-11 12:40:05"), Some(utc), "no offset means Tashkent");
        assert_eq!(parse("2026-11-11T02:40:05-05:00"), Some(utc));
        assert_eq!(hm(utc), "12:40");
        assert_eq!(dmy(utc), "11.11.2026");
        assert_eq!(stamp(utc), "2026-11-11 12:40:05");
        assert_eq!(parse("not a date"), None);
        assert_eq!(parse("2026-13-01T00:00:00Z"), None);
    }

    #[test]
    fn days_across_midnight_and_leap_years() {
        let late = parse("2026-11-11T23:59:00+05:00").unwrap();
        let early = parse("2026-11-12T00:01:00+05:00").unwrap();
        assert!(!same_day(late, early));
        assert_eq!(dmy(parse("2028-02-29T10:00:00+05:00").unwrap()), "29.02.2028");
        assert_eq!(civil_from_days(days_from_civil(1999, 12, 31)), (1999, 12, 31));
    }

    #[test]
    fn working_days_start_at_the_hour() {
        let at = |t: &str| parse(t).unwrap();
        assert_eq!(day_start(at("2026-11-12T09:30:00+05:00"), 5), at("2026-11-12T05:00:00+05:00"));
        assert_eq!(day_start(at("2026-11-12T01:10:00+05:00"), 5), at("2026-11-11T05:00:00+05:00"));
        assert_eq!(day_start(at("2026-11-12T05:00:00+05:00"), 5), at("2026-11-12T05:00:00+05:00"));
    }
}
