use super::*;
use crate::server_orders::watch::Sender;

/// One report, with these senders: the address, its messages, and how many of them passed.
fn sum(senders: &[(&str, u64, u64)]) -> Reports {
    Reports {
        reports: 1,
        unreadable: 0,
        messages: senders.iter().map(|(_, messages, _)| messages).sum(),
        passed: senders.iter().map(|(_, _, passed)| passed).sum(),
        senders: senders.iter().map(|(address, messages, passed)| Sender { address: address.parse().unwrap(), messages: *messages, passed: *passed }).collect(),
    }
}

#[test]
fn no_reports_yet_is_said_calmly() {
    let found = findings(&Reports::default(), &[]);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].level, found[0].words.key.as_str()), (Level::Ok, "azworkspace-rep-dmarc-none-yet"));
    assert!((share(0, 0) - 1.0).abs() < 1e-9);
}

#[test]
fn nearly_everything_passing_is_one_good_row() {
    let found = findings(&sum(&[("203.0.113.7", 99, 99), ("198.51.100.4", 1, 0)]), &["203.0.113.7".to_string()]);
    assert_eq!(found.len(), 2, "the good row, then the one source below the line");
    assert_eq!(found[0].level, Level::Ok);
    assert_eq!(found[0].words.get("percent"), Some("99"));
}

#[test]
fn a_failing_source_is_named_and_the_own_one_is_told_apart_from_a_stranger() {
    let own_ones = ["203.0.113.9".to_string(), "2001:DB8:0::1".to_string()];
    let found = findings(&sum(&[("198.51.100.4", 10, 0), ("203.0.113.7", 6, 6), ("203.0.113.9", 4, 0), ("2001:db8::1", 4, 0)]), &own_ones);
    assert_eq!(found[0].level, Level::Warn);
    let key = |id: &str| found.iter().find(|c| c.id == id).unwrap().words.key.clone();
    assert_eq!(key("rep-dmarc-source-203.0.113.9"), "azworkspace-rep-dmarc-own-fails");
    assert_eq!(key("rep-dmarc-source-2001:db8::1"), "azworkspace-rep-dmarc-own-fails", "an address has more than one spelling");
    assert_eq!(key("rep-dmarc-source-198.51.100.4"), "azworkspace-rep-dmarc-other-fails");
    let other = found.iter().find(|c| c.id == "rep-dmarc-source-198.51.100.4").unwrap();
    assert_eq!((other.words.get("failed"), other.words.get("messages")), (Some("10"), Some("10")));
}

#[test]
fn only_the_first_few_failing_sources_are_named() {
    let addresses: Vec<String> = (1..=8).map(|i| format!("198.51.100.{i}")).collect();
    let rows: Vec<(&str, u64, u64)> = addresses.iter().map(|address| (address.as_str(), 10, 0)).collect();
    assert_eq!(findings(&sum(&rows), &[]).len(), 1 + MAX_NAMED);
}
