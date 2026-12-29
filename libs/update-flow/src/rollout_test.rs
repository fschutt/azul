use std::collections::BTreeMap;

use super::*;

struct Fake {
    turnouts: BTreeMap<String, Turnout>,
    bad_later: Vec<String>,
    calls: Vec<String>,
    back_fails: bool,
}

impl Machines for Fake {
    fn update(&mut self, name: &str) -> Turnout {
        self.calls.push(format!("update {name}"));
        self.turnouts.get(name).cloned().unwrap_or(Turnout::Updated)
    }

    fn watch(&mut self, name: &str) -> Result<(), String> {
        self.calls.push(format!("watch {name}"));
        if self.bad_later.iter().any(|bad| bad == name) { Err("fell over".into()) } else { Ok(()) }
    }

    fn back(&mut self, name: &str) -> Result<(), String> {
        self.calls.push(format!("back {name}"));
        if self.back_fails { Err("no".into()) } else { Ok(()) }
    }
}

fn go(turnouts: &[(&str, Turnout)], bad_later: &[&str], after: AfterFault) -> (Vec<&'static str>, Vec<String>) {
    let mut fake = Fake { turnouts: turnouts.iter().map(|(name, turnout)| (name.to_string(), turnout.clone())).collect(), bad_later: bad_later.iter().map(ToString::to_string).collect(), calls: Vec::new(), back_fails: false };
    let names = ["a", "b", "c"].map(String::from);
    let mut last = BTreeMap::new();
    let out = run(&mut fake, &names, after, &mut |name, step| {
        last.insert(name.to_string(), step.clone());
    });
    // who listens knows the same as who reads the answer
    assert_eq!(out.iter().cloned().collect::<BTreeMap<_, _>>(), last);
    (out.iter().map(|(_, step)| step.word()).collect(), fake.calls)
}

#[test]
fn each_is_watched_before_the_next_begins() {
    let (words, calls) = go(&[], &[], AfterFault::TakeAllBack);
    assert_eq!(words, ["updated"; 3]);
    assert_eq!(calls, ["update a", "watch a", "update b", "watch b", "update c", "watch c"]);
}

#[test]
fn a_bad_first_one_stops_the_run() {
    let (words, calls) = go(&[("a", Turnout::Old("no".into()))], &[], AfterFault::TakeAllBack);
    assert_eq!(words, ["old", "skipped", "skipped"]);
    assert_eq!(calls, ["update a"]);
}

#[test]
fn a_fault_takes_all_back_or_leaves_the_good_ones() {
    assert_eq!(go(&[], &["b"], AfterFault::TakeAllBack), (vec!["taken-back", "old", "skipped"], ["update a", "watch a", "update b", "watch b", "back b", "back a"].map(String::from).to_vec()));
    assert_eq!(go(&[], &["b"], AfterFault::LeaveGood).0, ["updated", "old", "skipped"]);
}

#[test]
fn one_that_is_not_known_counts_as_changed() {
    let (words, calls) = go(&[("b", Turnout::NotKnown("lost".into()))], &[], AfterFault::TakeAllBack);
    assert_eq!(words, ["taken-back", "taken-back", "skipped"]);
    assert_eq!(calls[3..], ["back b", "back a"]);
}

#[test]
fn one_without_a_version_stops_nobody() {
    assert_eq!(go(&[("a", Turnout::NoVersion("no file".into())), ("b", Turnout::Current)], &[], AfterFault::TakeAllBack).0, ["no-version", "current", "updated"]);
}

#[test]
fn one_that_does_not_answer_is_not_good_and_stops_nobody() {
    let (words, calls) = go(&[("a", Turnout::NotTried("no answer".into()))], &[], AfterFault::LeaveGood);
    assert_eq!(words, ["not-tried", "updated", "updated"]);
    assert_eq!(calls, ["update a", "update b", "watch b", "update c", "watch c"]);
}
