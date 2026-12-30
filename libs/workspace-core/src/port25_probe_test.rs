use super::*;
use crate::{
    metrics::testkit::Server,
    server_orders::watch::{Done, Order},
};

fn answer(knocked: &[Knock]) -> Port25 {
    Port25 { hosts: knocked.iter().enumerate().map(|(at, knock)| (format!("h{at}.example"), *knock)).collect() }
}

const GREETED: Knock = Knock::Greeted { code: 220 };

#[test]
fn the_server_calls_the_hosts_and_its_answers_stay_with_their_names() {
    let server = Server::says(Done::Knocked(vec![GREETED, Knock::Refused, Knock::TimedOut, Knock::NoName]));
    let found = probe(&server).unwrap();
    assert_eq!(found.hosts.iter().map(|(host, _)| host.as_str()).collect::<Vec<_>>(), HOSTS);
    assert_eq!(found.hosts.iter().map(|(_, knock)| *knock).collect::<Vec<_>>(), [GREETED, Knock::Refused, Knock::TimedOut, Knock::NoName]);
    let [Order::Knock { hosts }] = &server.orders()[..] else { panic!("one question") };
    assert_eq!(hosts.len(), HOSTS.len());
    // an answer for fewer hosts belongs to none of them
    assert_eq!(probe(&Server::says(Done::Knocked(vec![GREETED]))).unwrap_err().key, "azworkspace-gap-answer-unreadable");
    assert_eq!(probe(&Server::down()).unwrap_err().key, "azworkspace-ssh-timeout");
}

#[test]
fn a_host_that_speaks_shows_the_way_is_open_also_when_it_refuses() {
    assert_eq!(answer(&[Knock::Greeted { code: 554 }]).verdict(), Port25Verdict::Open);
}

#[test]
fn one_greeting_is_open_whatever_the_others_said() {
    assert_eq!(answer(&[Knock::Refused, Knock::TimedOut, GREETED]).verdict(), Port25Verdict::Open);
}

#[test]
fn two_hosts_that_did_not_greet_are_shut() {
    assert_eq!(answer(&[Knock::Refused, Knock::TimedOut, Knock::NoName]).verdict(), Port25Verdict::Shut);
    assert_eq!(answer(&[Knock::Silent, Knock::Silent]).verdict(), Port25Verdict::Shut);
}

#[test]
fn too_few_answers_are_unclear_never_shut() {
    assert_eq!(answer(&[]).verdict(), Port25Verdict::Unclear);
    assert_eq!(answer(&[Knock::NoName, Knock::NoName, Knock::NoName]).verdict(), Port25Verdict::Unclear, "no DNS at all is not a closed port");
    assert_eq!(answer(&[Knock::TimedOut, Knock::NoName]).verdict(), Port25Verdict::Unclear);
    assert_eq!(answer(&[Knock::Failed, Knock::Failed]).verdict(), Port25Verdict::Unclear);
}

#[test]
fn the_words_are_the_same_whatever_the_provider() {
    assert_eq!(answer(&[GREETED]).words().key, "azworkspace-port25-open");
    assert_eq!(answer(&[Knock::Refused, Knock::Refused]).words().key, "azworkspace-port25-shut");
    assert_eq!(answer(&[]).words().key, "azworkspace-port25-unclear");
}

#[test]
fn the_probe_is_not_run_by_itself_until_the_ticket_is_filed() {
    let state = Port25State::new();
    assert!(!state.due(1_000_000));
}

#[test]
fn after_filing_the_probe_is_due_at_once_then_every_four_hours() {
    let mut state = Port25State::new();
    state.filed(1000);
    assert!(state.due(1000), "no probe since filing");
    state.recorded(1000, Port25Verdict::Shut);
    assert!(!state.due(1000 + REPROBE_SECONDS - 1));
    assert!(state.due(1000 + REPROBE_SECONDS));
    // a probe from before the filing does not count as one after it
    let mut older = Port25State::new();
    older.recorded(10, Port25Verdict::Shut);
    older.filed(5000);
    assert!(older.due(5001));
}

#[test]
fn an_open_way_ends_the_probing() {
    let mut state = Port25State::new();
    state.filed(0);
    state.recorded(100, Port25Verdict::Open);
    assert!(state.is_open() && !state.due(100 + 10 * REPROBE_SECONDS));
}

#[test]
fn the_probe_gives_up_after_thirty_days_and_says_so() {
    let mut state = Port25State::new();
    state.filed(0);
    state.recorded(GIVE_UP_SECONDS - 10, Port25Verdict::Shut);
    assert!(!state.gave_up(GIVE_UP_SECONDS - 1));
    assert!(!state.due(GIVE_UP_SECONDS - 10 + REPROBE_SECONDS - 1));
    assert!(state.gave_up(GIVE_UP_SECONDS));
    assert!(!state.due(GIVE_UP_SECONDS * 2));
}

#[test]
fn an_unclear_probe_does_not_replace_a_verdict() {
    let mut state = Port25State::new();
    state.recorded(1, Port25Verdict::Shut);
    state.recorded(2, Port25Verdict::Unclear);
    assert_eq!(state.last, Some((1, Port25Verdict::Shut)));
    let mut fresh = Port25State::new();
    fresh.recorded(3, Port25Verdict::Unclear);
    assert_eq!(fresh.last, Some((3, Port25Verdict::Unclear)));
}

#[test]
fn the_state_file_is_versioned_and_a_damaged_one_starts_again() {
    let mut state = Port25State::new();
    state.filed(7);
    state.recorded(9, Port25Verdict::Shut);
    assert_eq!(Port25State::from_json(&state.to_json()), state);
    for bad in ["", "not json", "{}", "{\"fmt_ver\":99,\"last\":null,\"filed_at\":5}", "[1,2]"] {
        assert_eq!(Port25State::from_json(bad), Port25State::new(), "{bad:?}");
    }
}
