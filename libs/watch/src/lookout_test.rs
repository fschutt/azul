use std::cell::RefCell;

use super::*;
use crate::{alert::Weight, help::NOW};

/// Pages by address. Each question is written down.
#[derive(Default)]
struct Pages {
    pages: BTreeMap<String, String>,
    own: Vec<Own>,
    asked: RefCell<Vec<(String, Option<String>)>>,
    /// Makes the answer of the database out of the question, in place of a page.
    database: Option<fn(&str) -> String>,
}

impl Fetch for Pages {
    fn get(&self, address: &str, mark: Option<&str>) -> Result<Page, String> {
        self.asked.borrow_mut().push((address.to_string(), mark.map(str::to_string)));
        let text = self.pages.get(address).ok_or("status 500")?;
        let is = crate::digest(text.as_bytes());
        Ok(if mark == Some(is.as_str()) { Page::Same } else { Page::New { mark: Some(is), text: text.clone() } })
    }

    fn post(&self, address: &str, json: &str) -> Result<String, String> {
        if let Some(answer) = self.database {
            return Ok(answer(json));
        }
        self.pages.get(address).cloned().ok_or_else(|| "status 500".to_string())
    }

    fn own(&self) -> Result<Vec<Own>, String> {
        Ok(self.own.clone())
    }
}

/// A round of a server where nobody has to look at anything yet.
fn round(list: &Programs, memory: &mut Memory, fetch: &dyn Fetch, now_ms: u64) -> Vec<Said> {
    super::round(list, memory, fetch, now_ms, Room::Hole.places())
}

const MAIL: &str = "https://api.github.com/repos/some/mail/security-advisories?per_page=100";
const TOUCHED: &str = r#"[{"ghsa_id":"GHSA-a","vulnerabilities":[{"vulnerable_version_range":"<= 1.3.2","patched_versions":"1.4.0"}]}]"#;

fn mail(version: &str) -> Programs {
    Programs::parse(&format!(r#"{{"programs":[{{"program":"mail","version":"{version}","list":{{"at":"github","project":"some/mail"}}}}]}}"#)).unwrap()
}

#[test]
fn a_hole_is_told_once_and_a_page_that_did_not_change_is_not_read_again() {
    let (mut pages, mut memory) = (Pages::default(), Memory::default());
    pages.pages.insert(MAIL.into(), "[]".into());
    assert_eq!(round(&mail("1.3.2"), &mut memory, &pages, NOW), vec![]);
    pages.pages.insert(MAIL.into(), TOUCHED.into());
    let said = round(&mail("1.3.2"), &mut memory, &pages, NOW);
    assert!(matches!(&said[..], [(what @ What::Hole { is_sure: true, fixed: Some(fixed), .. }, _)] if fixed == "1.4.0" && what.weight() == Weight::Warning), "{said:?}");
    assert_eq!(round(&mail("1.3.2"), &mut memory, &pages, NOW), vec![]);
    assert!(pages.asked.borrow().last().unwrap().1.is_some(), "asked with the mark");
    // our version went back: the same page counts again
    assert_eq!(round(&mail("1.4.0"), &mut memory, &pages, NOW), vec![]);
    assert_eq!(round(&mail("1.3.1"), &mut memory, &pages, NOW).len(), 1);
}

#[test]
fn a_source_that_does_not_answer_is_told_once_and_is_not_no_holes() {
    let (pages, mut memory) = (Pages::default(), Memory::default());
    assert_eq!(round(&mail("1"), &mut memory, &pages, NOW), vec![]);
    let said = round(&mail("1"), &mut memory, &pages, NOW + LATE_MS);
    assert!(matches!(&said[..], [(What::NotLooked { since_ms: NOW, .. }, why)] if why == &["status 500"]), "{said:?}");
    assert_eq!(round(&mail("1"), &mut memory, &pages, NOW + 2 * LATE_MS), vec![]);
}

#[test]
fn one_hole_of_a_package_with_two_names_is_told_once() {
    let (mut pages, mut memory) = (Pages::default(), Memory::default());
    pages.pages.insert(format!("{DATABASE}querybatch"), r#"{"results":[{"vulns":[{"id":"GHSA-x"},{"id":"RUSTSEC-1"}]}]}"#.into());
    pages.pages.insert(format!("{DATABASE}vulns/GHSA-x"), r#"{"id":"GHSA-x","aliases":["RUSTSEC-1","CVE-1"],"summary":"s","affected":[{"ranges":[{"events":[{"introduced":"0"},{"fixed":"1.2.0"}]}]}]}"#.into());
    let mut list = Programs { packages: vec![Package { ecosystem: "crates.io".into(), name: "x".into(), version: "1.0.0".into() }], ..Programs::default() };
    let said = round(&list, &mut memory, &pages, NOW);
    assert!(matches!(&said[..], [(What::Hole { id, fixed: Some(fixed), .. }, _)] if id == "GHSA-x" && fixed == "1.2.0"), "{said:?}");
    assert_eq!(pages.asked.borrow().len(), 1);
    // a person looked at it under its other name
    list.known.insert("RUSTSEC-1".into());
    assert_eq!(round(&list, &mut Memory::default(), &pages, NOW), vec![]);
}

#[test]
fn a_list_of_programs_is_checked() {
    assert!(Programs::parse(r#"{"programs":[{"program":"a","version":"1","list":{"at":"github","project":"a/../b"}}]}"#).is_err());
    assert!(Programs::parse(r#"{"program":[]}"#).is_err());
    let many: Vec<Used> = (0..9).map(|number| Used { program: "a".into(), version: "1".into(), list: List::Github { project: format!("a/{number}") } }).collect();
    assert!(Programs::parse(&serde_json::to_string(&Programs { programs: many, ..Programs::default() }).unwrap()).is_err());
}

#[test]
fn a_hole_of_our_own_program_is_told_without_any_list() {
    let own = Own { program: "azci".into(), version: "0.2.0+gabc".into(), manifest: "hole AZ-1 high - 0.2.1 words".into() };
    let (mut pages, mut memory) = (Pages::default(), Memory::default());
    pages.own.push(own);
    let said = round(&Programs::default(), &mut memory, &pages, NOW);
    assert!(matches!(&said[..], [(What::Hole { id, is_sure: true, .. }, _)] if id == "AZ-1"), "{said:?}");
    assert_eq!(round(&Programs::default(), &mut memory, &pages, NOW + OWN_MS), vec![]);
}

#[test]
fn many_holes_of_one_program_are_one_alert() {
    let (mut pages, mut memory) = (Pages::default(), Memory::default());
    let many: Vec<String> = (0..9).map(|number| format!(r#"{{"ghsa_id":"GHSA-{number}","summary":"s{number}","vulnerabilities":[{{"vulnerable_version_range":"< 2"}}]}}"#)).collect();
    pages.pages.insert(MAIL.into(), format!("[{}]", many.join(",")));
    let said = round(&mail("1"), &mut memory, &pages, NOW);
    assert!(matches!(&said[..], [(What::Hole { id, .. }, words)] if id == "GHSA-0 and 8 more" && words.len() == 9 && words[8].contains("GHSA-8")), "{said:?}");
}

#[test]
fn one_list_gives_a_few_alerts_whatever_is_used_of_it() {
    // three holes, and three versions that have all of them
    let some: Vec<String> = (0..3).map(|number| format!(r#"{{"ghsa_id":"GHSA-{number}","summary":"s","vulnerabilities":[{{"vulnerable_version_range":"< 2"}}]}}"#)).collect();
    let mut pages = Pages::default();
    pages.pages.insert(MAIL.into(), format!("[{}]", some.join(",")));
    let list = Programs { programs: ["1.0", "1.1", "1.2"].iter().flat_map(|version| mail(version).programs).collect(), ..Programs::default() };
    let said = round(&list, &mut Memory::default(), &pages, NOW);
    assert!(matches!(&said[..], [(What::Hole { version, id, .. }, words)] if version == "1.0" && id == "GHSA-0 and 8 more" && words.iter().filter(|word| word.contains("1.2")).count() == 3), "{said:?}");
    // and so do our own releases
    let mut pages = Pages::default();
    let holes: Vec<String> = (0..9).map(|number| format!("hole AZ-{number} high - 0.2.1 words")).collect();
    pages.own.push(Own { program: "azci".into(), version: "0.2.0".into(), manifest: holes.join("\n") });
    let said = round(&Programs::default(), &mut Memory::default(), &pages, NOW);
    assert!(matches!(&said[..], [(What::Hole { id, is_sure: true, .. }, words)] if id == "AZ-0 and 8 more" && words.len() == 9), "{said:?}");
}

/// Packages for two questions, and a database in which the first 12 of each question have one hole each: 12 of the first, and all 10 of the second one.
fn two_questions() -> (Programs, Pages) {
    let packages: Vec<Package> = (0..MOST_ASKED + 10).map(|number| Package { ecosystem: "crates.io".into(), name: format!("p{number}"), version: "1.0.0".into() }).collect();
    let mut pages = Pages { database: Some(|question| {
        let row = |number: usize| if number < 12 { format!(r#"{{"vulns":[{{"id":"H-{number}"}}]}}"#) } else { "{}".to_string() };
        format!(r#"{{"results":[{}]}}"#, (0..question.matches("crates.io").count()).map(row).collect::<Vec<_>>().join(","))
    }), ..Pages::default() };
    for number in 0..12 {
        pages.pages.insert(format!("{DATABASE}vulns/H-{number}"), format!(r#"{{"id":"H-{number}","summary":"s","affected":[]}}"#));
    }
    (Programs { packages, ..Programs::default() }, pages)
}

#[test]
fn a_round_reads_a_few_entries_of_the_database_for_all_packages_and_the_next_one_the_others() {
    let ((list, pages), mut memory) = (two_questions(), Memory::default());
    let mut told = |at: u64| round(&list, &mut memory, &pages, at).len();
    assert_eq!([told(NOW), told(NOW + EVERY_MS), told(NOW + 2 * EVERY_MS)], [MOST_ENTRIES, 12 + 10 - MOST_ENTRIES, 0]);
}

#[test]
fn an_entry_that_cannot_be_read_is_told_after_an_hour_and_hides_none_behind_it() {
    let ((list, mut pages), mut memory) = (two_questions(), Memory::default());
    // the last one of the first question; the second question has only ten, so its entries can all be read
    pages.pages.remove(&format!("{DATABASE}vulns/H-11"));
    let mut told = |at: u64| round(&list, &mut memory, &pages, at).into_iter().map(|(what, _)| what).collect::<Vec<_>>();
    let holes = |all: Vec<What>| all.iter().filter(|what| matches!(what, What::Hole { .. })).count();
    assert_eq!((holes(told(NOW)), holes(told(NOW + EVERY_MS)), told(NOW + 2 * EVERY_MS)), (MOST_ENTRIES - 1, 12 + 10 - MOST_ENTRIES, vec![]));
    assert!(matches!(&told(NOW + LATE_MS)[..], [What::NotLooked { source, .. }] if source == ENTRIES));
    assert_eq!(told(NOW + LATE_MS + EVERY_MS), vec![]);
}

#[test]
fn an_entry_that_can_never_be_read_does_not_hide_that_the_whole_database_is_silent() {
    let ((list, mut pages), mut memory) = (two_questions(), Memory::default());
    pages.pages.remove(&format!("{DATABASE}vulns/H-11"));
    let silent = |said: Vec<Said>| said.into_iter().filter_map(|(what, _)| if let What::NotLooked { source, since_ms } = what { Some((source, since_ms)) } else { None }).collect::<Vec<_>>();
    let rounds = LATE_MS / EVERY_MS;
    let told: Vec<_> = (0..=rounds).flat_map(|at| silent(round(&list, &mut memory, &pages, NOW + at * EVERY_MS))).collect();
    assert_eq!(told, [(ENTRIES.to_string(), NOW)]);
    // and now nothing answers any more
    let last = NOW + LATE_MS;
    pages.database = None;
    let told: Vec<_> = (1..=rounds).flat_map(|at| silent(round(&list, &mut memory, &pages, last + at * EVERY_MS))).collect();
    assert_eq!(told, [(DATABASE.to_string(), last)]);
}

#[test]
fn entries_that_were_withdrawn_take_no_place_from_the_others() {
    let ((list, mut pages), mut memory) = (two_questions(), Memory::default());
    for number in 0..11 {
        pages.pages.insert(format!("{DATABASE}vulns/H-{number}"), format!(r#"{{"id":"H-{number}","withdrawn":"2026-12-01T00:00:00Z"}}"#));
    }
    // only the last one of the first question is a hole
    let count = |memory: &mut Memory, at: u64| (round(&list, memory, &pages, at).len(), pages.asked.borrow_mut().drain(..).count());
    assert_eq!(count(&mut memory, NOW), (1, 12));
    assert_eq!(count(&mut memory, NOW + EVERY_MS), (0, 0), "read once");
    assert_eq!(count(&mut memory, NOW + WITHDRAWN_MS), (0, 11), "it may be back a day later");
}

#[test]
fn a_hole_that_finds_no_place_is_told_when_a_person_has_looked_at_the_others() {
    let ((mut list, mut pages), mut memory) = (two_questions(), Memory::default());
    list.programs = mail("1.3.2").programs;
    pages.pages.insert(MAIL.into(), TOUCHED.into());
    pages.own.push(Own { program: "azci".into(), version: "0.2.0".into(), manifest: "hole AZ-1 high - 0.2.1 words".into() });
    let mut told = |at: u64, room: usize| super::round(&list, &mut memory, &pages, at, room).len();
    assert_eq!(told(NOW, 0), 0);
    assert_eq!(told(NOW + EVERY_MS, 3), 3, "three of the database");
    // ours, the one of the mail server, and as many of the database as one round reads
    assert_eq!(told(NOW + 2 * EVERY_MS, Room::Hole.places()), 1 + 1 + MOST_ENTRIES);
    assert_eq!(told(NOW + 3 * EVERY_MS, Room::Hole.places()), 12 + 10 - MOST_ENTRIES - 3);
}

#[test]
fn an_alert_has_no_more_holes_than_lines() {
    let hole = |number: usize| (What::Hole { program: "mail".into(), version: "1".into(), id: format!("H-{number}"), is_sure: true, fixed: None }, vec!["words".to_string()]);
    let said = together((0..2 * MOST_LINES + 1).map(hole).collect());
    let lines: Vec<(String, usize)> = said.into_iter().map(|(what, words)| (if let What::Hole { id, .. } = what { id } else { String::new() }, words.len())).collect();
    assert_eq!(lines, [("H-0 and 199 more".to_string(), MOST_LINES), ("H-200 and 199 more".to_string(), MOST_LINES), ("H-400".to_string(), 1)]);
}

#[test]
fn a_database_that_reads_no_entry_is_asked_for_a_few_only() {
    let ((list, mut pages), mut memory) = (two_questions(), Memory::default());
    pages.pages.clear();
    assert_eq!(round(&list, &mut memory, &pages, NOW), vec![]);
    assert_eq!(pages.asked.borrow().len(), 2 * MOST_FAILED, "three of each question");
}
