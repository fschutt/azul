use chrono::{Duration, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;

use super::{vtimezone, Zone, Zones};
use crate::doc::{Component, Doc};

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, 0).unwrap()
}

fn calendar(body: &str) -> Component {
    Doc::parse(&format!("BEGIN:VCALENDAR\r\n{body}END:VCALENDAR\r\n")).unwrap().root("VCALENDAR").unwrap().clone()
}

/// A zone read by the rules in the text alone: its name is none of the database.
fn by_rules(tz: Tz, year: i32) -> Zone {
    let mut zone = vtimezone(tz, year);
    zone.set(azul_pim::content_line::ContentLine::new("TZID", "Our office"));
    Zones::of(&calendar(&zone.to_text())).named("Our office")
}

#[test]
fn names_are_found_behind_prefixes_and_by_the_windows_table() {
    let zones = Zones::default();
    let berlin = Zone::Named(Tz::Europe__Berlin);
    for name in ["Europe/Berlin", "/mozilla.org/20050126_1/Europe/Berlin", "/freeassociation.sourceforge.net/Europe/Berlin", "W. Europe Standard Time"] {
        assert_eq!(zones.named(name), berlin, "{name}");
    }
    assert_eq!(zones.named("America/Argentina/Buenos_Aires"), Zone::Named(Tz::America__Argentina__Buenos_Aires));
    assert_eq!(zones.named("Etc/UTC"), Zone::Utc);
    assert_eq!(zones.named("Our office"), Zone::Unknown("Our office".into()));
}

#[test]
fn every_windows_name_of_the_table_is_a_zone_of_the_database() {
    for (windows, name) in &super::WINDOWS {
        assert!(name.parse::<Tz>().is_ok(), "{windows}: {name}");
    }
}

#[test]
fn a_named_zone_changes_its_clocks() {
    let berlin = Zone::Named(Tz::Europe__Berlin);
    let there = Tz::UTC;
    assert_eq!(berlin.to_utc(at(2026, 7, 1, 9, 0), there), at(2026, 7, 1, 7, 0));
    assert_eq!(berlin.to_utc(at(2026, 12, 1, 9, 0), there), at(2026, 12, 1, 8, 0));
    assert_eq!(berlin.at_utc(at(2026, 7, 1, 7, 0), there), at(2026, 7, 1, 9, 0));
    // 25 October 2026, 02:30 comes twice: the first one; 29 March, 02:30 does not exist
    assert_eq!(berlin.to_utc(at(2026, 10, 25, 2, 30), there), at(2026, 10, 25, 0, 30));
    assert_eq!(berlin.to_utc(at(2026, 3, 29, 2, 30), there), at(2026, 3, 29, 1, 30));
}

/// The rules made here, read back by the reader of rules, say the same as the database: at every hour
/// around every change, over years.
#[test]
fn the_rules_written_for_a_zone_say_what_the_database_says() {
    for tz in [Tz::Europe__Berlin, Tz::America__New_York, Tz::Australia__Sydney, Tz::Asia__Tokyo, Tz::America__St_Johns, Tz::Africa__Casablanca, Tz::Asia__Kolkata] {
        let rules = by_rules(tz, 2026);
        assert!(matches!(rules, Zone::Rules(_)), "{tz}");
        let named = Zone::Named(tz);
        let mut utc = at(2026, 1, 1, 0, 30);
        while utc < at(2030, 1, 1, 0, 0) {
            assert_eq!(rules.at_utc(utc, Tz::UTC), named.at_utc(utc, Tz::UTC), "{tz} at {utc}");
            let local = named.at_utc(utc, Tz::UTC);
            // the hour that comes twice has two answers
            if named.to_utc(local, Tz::UTC) == utc {
                let back = rules.to_utc(local, Tz::UTC);
                assert!((back - utc).abs() <= Duration::hours(1), "{tz} {local}: {back} for {utc}");
            }
            utc += Duration::hours(5);
        }
    }
}

#[test]
fn a_zone_with_a_yearly_rule_is_written_short() {
    let text = vtimezone(Tz::Europe__Berlin, 2026).to_text();
    assert!(text.contains("TZID:Europe/Berlin\r\n"), "{text}");
    assert!(text.contains("RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\n"), "{text}");
    assert!(text.contains("RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n"), "{text}");
    assert!(text.contains("TZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nTZNAME:CEST"), "{text}");
    let text = vtimezone(Tz::America__New_York, 2026).to_text();
    assert!(text.contains("BYMONTH=3;BYDAY=2SU") && text.contains("BYMONTH=11;BYDAY=1SU"), "{text}");
    let text = vtimezone(Tz::Asia__Tokyo, 2026).to_text();
    assert_eq!(text.matches("BEGIN:STANDARD").count(), 1, "{text}");
    assert!(!text.contains("RRULE") && text.contains("TZOFFSETTO:+0900"), "{text}");
}

#[test]
fn a_time_without_a_zone_is_the_readers() {
    assert_eq!(Zone::Floating.to_utc(at(2026, 7, 1, 9, 0), Tz::Europe__Berlin), at(2026, 7, 1, 7, 0));
    assert_eq!(Zone::Floating.at_utc(at(2026, 7, 1, 7, 0), Tz::Europe__Berlin), at(2026, 7, 1, 9, 0));
}

#[test]
fn broken_rules_are_no_rules() {
    let text = "BEGIN:VTIMEZONE\r\nTZID:Bad\r\nBEGIN:STANDARD\r\nDTSTART:x\r\nTZOFFSETFROM:+9999\r\nTZOFFSETTO:0\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n";
    assert_eq!(Zones::of(&calendar(text)).named("Bad"), Zone::Unknown("Bad".into()));
}
