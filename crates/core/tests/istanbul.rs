//! The cafe's clock in Istanbul (UTC+3, Sultan Tandir's build): its own test
//! binary, because the offset is process-wide and the unit tests read
//! Tashkent's. Every test here sets Istanbul first (the same value, so the
//! order they run in does not matter).

use alpha_pos_core::time::{self, ISTANBUL, TASHKENT};

fn istanbul() {
    time::set_utc_offset(ISTANBUL);
}

#[test]
fn clocks_and_dates_read_istanbul_time() {
    istanbul();
    assert_eq!(time::utc_offset(), 3 * 3600);
    assert_eq!(time::zone_name(), "Europe/Istanbul");
    assert_eq!(time::offset_suffix(), "+03:00");
    let utc = time::parse("2026-11-11T07:40:05Z").unwrap();
    // The till's own stamps carry their offset: the instant is the same.
    assert_eq!(time::parse("2026-11-11T10:40:05+03:00"), Some(utc));
    assert_eq!(time::parse("2026-11-11T12:40:05+05:00"), Some(utc));
    assert_eq!(time::hm(utc), "10:40");
    assert_eq!(time::dmy(utc), "11.11.2026");
    assert_eq!(time::stamp(utc), "2026-11-11 10:40:05");
    assert_eq!(time::iso_date(utc), "2026-11-11");
}

#[test]
fn a_stamp_without_an_offset_is_istanbul_time() {
    istanbul();
    let utc = time::parse("2026-11-11T07:40:05Z").unwrap();
    assert_eq!(time::parse("2026-11-11 10:40:05"), Some(utc));
    assert_eq!(time::parse("2026-11-11T10:40:05.5"), Some(utc));
}

#[test]
fn the_date_turns_at_istanbul_midnight() {
    istanbul();
    // 20:59 UTC is 23:59 in Istanbul (and already 01:59 the next day in Tashkent).
    let late = time::parse("2026-12-23T20:59:00Z").unwrap();
    let early = time::parse("2026-12-23T21:01:00Z").unwrap();
    assert_eq!(time::dmy(late), "23.12.2026");
    assert_eq!(time::hm(late), "23:59");
    assert_eq!(time::dmy(early), "24.12.2026");
    assert_eq!(time::hm(early), "00:01");
    assert!(!time::same_day(late, early));
    // 22:00 UTC on the 31st is New Year in Istanbul.
    assert_eq!(time::dmy(time::parse("2026-12-31T21:00:00Z").unwrap()), "01.01.2027");
    assert_eq!(time::dmy(time::parse("2026-12-31T20:59:59Z").unwrap()), "31.12.2026");
}

#[test]
fn working_days_start_at_the_istanbul_hour() {
    istanbul();
    let at = |t: &str| time::parse(t).unwrap();
    // A working day that starts at 05:00 Istanbul time (02:00 UTC).
    assert_eq!(time::day_start(at("2026-11-12T09:30:00+03:00"), 5), at("2026-11-12T05:00:00+03:00"));
    assert_eq!(time::day_start(at("2026-11-12T01:10:00+03:00"), 5), at("2026-11-11T05:00:00+03:00"), "a night shift's 01:00 is the day before");
    assert_eq!(time::day_start(at("2026-11-12T05:00:00+03:00"), 5), at("2026-11-12T05:00:00+03:00"));
    assert_eq!(time::day_start(at("2026-11-12T02:00:00Z"), 5), at("2026-11-12T02:00:00Z"));
    // 04:30 Istanbul is still the day before, though it is 06:30 in Tashkent.
    assert_eq!(time::day_start(at("2026-11-12T01:30:00Z"), 5), at("2026-11-11T02:00:00Z"));
}

#[test]
fn summer_and_winter_are_the_same_offset() {
    istanbul();
    // No daylight saving since 2016: July reads +3 like December.
    let july = time::parse("2026-07-15T09:00:00Z").unwrap();
    assert_eq!(time::hm(july), "12:00");
    let december = time::parse("2026-12-15T09:00:00Z").unwrap();
    assert_eq!(time::hm(december), "12:00");
    assert_ne!(ISTANBUL, TASHKENT);
}
