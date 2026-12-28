use super::*;
use crate::{stalwart_plan::DEFAULT_STALWART, upgrade::parse_version};

#[test]
fn the_version_the_app_installs_has_no_known_hole() {
    let version = parse_version(DEFAULT_STALWART).unwrap();
    assert!(of(&known(), version).is_empty(), "{:?}", of(&known(), version));
}

#[test]
fn an_older_version_has_the_holes_that_were_closed_after_it() {
    let known = known();
    let names = |version: Version| of(&known, version).iter().map(|h| h.advisory.clone()).collect::<Vec<_>>();
    assert_eq!(names(v(1, 3, 1)).len(), 7);
    assert!(names(v(1, 3, 0)).contains(&"GHSA-835h-7v8h-pvm5".to_string()));
    assert!(!names(v(1, 2, 4)).contains(&"GHSA-835h-7v8h-pvm5".to_string()), "only 1.3.0 has it");
    assert!(!names(v(1, 2, 4)).contains(&"GHSA-xw2w-jwmw-v6g9".to_string()), "closed in 1.2.4 itself");
    assert_eq!(names(v(1, 1, 1)).len(), KNOWN.len() - 2, "all but the ones that came with 1.2.0 and 1.3.0");
    assert_eq!(of(&known, v(1, 2, 4)).iter().filter(|h| h.severity == Severity::Serious).count(), 4);
}

#[test]
fn every_entry_is_an_advisory_once() {
    let known = known();
    let names: std::collections::HashSet<&str> = known.iter().map(|h| h.advisory.as_str()).collect();
    assert_eq!(names.len(), known.len());
    assert!(known.iter().all(|h| h.advisory.starts_with("GHSA-") && h.advisory.len() == 19));
    assert!(known.iter().all(|h| h.since.is_none_or(|since| since < h.fixed_in)));
}
