use std::collections::VecDeque;

use azlin_contract::silent::Heard::{Answer, NotAsked, Nothing, OtherKey};

use super::*;

/// Servers that answer by a plan: one row for each round, and the last row goes on for ever.
struct Plan(VecDeque<Vec<Heard>>);

impl Plan {
    fn new(rounds: &[&[Heard]]) -> Plan {
        Plan(rounds.iter().map(|round| round.to_vec()).collect())
    }
}

impl Asks for Plan {
    fn ask(&mut self) -> Result<BTreeMap<String, Heard>, Failure> {
        let round = if self.0.len() > 1 { self.0.pop_front() } else { self.0.front().cloned() };
        let named = round.into_iter().flatten().enumerate();
        Ok(named.map(|(at, heard)| (format!("server {}", at + 1), heard)).collect())
    }
}

/// A clock that goes on only when somebody waits.
#[derive(Default)]
struct Still(Duration);

impl Pauses for Still {
    fn now(&self) -> Duration {
        self.0
    }

    fn wait(&mut self, time: Duration) {
        self.0 += time;
    }
}

fn checked(rounds: &[&[Heard]]) -> Checked {
    check(&mut Plan::new(rounds), &mut Still::default()).expect("servers are known")
}

#[test]
fn three_servers_that_answer_are_asked_once() {
    let checked = checked(&[&[Answer, Answer, Answer]]);
    assert_eq!((checked.rounds, checked.exit(), checked.code()), (1, exit::OK, "all-answer"));
    assert_eq!(
        checked.text(),
        "all 3 storage servers answer\n  server 1: answers\n  server 2: answers\n  server 3: answers\n"
    );
}

#[test]
fn a_server_that_loses_one_packet_is_not_named() {
    let checked = checked(&[&[Answer, Nothing, Answer], &[Answer, Answer, Answer]]);
    assert_eq!((checked.rounds, checked.code()), (2, "all-answer"));
}

#[test]
fn the_silent_server_is_named_and_the_script_hears_it() {
    let checked = checked(&[&[Answer, Nothing, OtherKey]]);
    assert_eq!((checked.exit(), checked.code()), (exit::TRY_LATER, "server-silent"));
    assert_eq!(
        checked.text(),
        "2 of 3 storage servers silent\n  server 1: answers\n  server 2: silent\n  server 3: another computer answers at its address\n"
    );
    let states: Vec<Value> = checked.json()["servers"].as_array().expect("a list").iter().map(|one| one["state"].clone()).collect();
    assert_eq!(states, ["answers", "silent", "other-key"]);
}

/// Without a network no server is called silent, in the text and in the words for scripts.
#[test]
fn a_computer_without_a_network_blames_no_server() {
    for (heard, code) in [(NotAsked, "no-network"), (Nothing, "nobody-answers")] {
        let checked = checked(&[&[heard, heard, heard]]);
        assert_eq!((checked.exit(), checked.code()), (exit::TRY_LATER, code));
        let said = format!("{}{}", checked.text(), checked.json());
        assert!(!said.contains("silent"), "{said}");
    }
}

#[test]
fn a_server_that_answers_now_and_then_ends_the_check_too() {
    let (on, off): (&[Heard], &[Heard]) = (&[Answer, Answer, Nothing], &[Answer, Nothing, Answer]);
    let checked = checked(&[on, off, on, off, on, off, on, off]);
    assert_eq!((checked.rounds, checked.code()), (ROUNDS, "server-unsteady"));
}

#[test]
fn no_known_server_is_a_matter_of_the_login() {
    let failure = check(&mut Plan::new(&[&[]]), &mut Still::default()).expect_err("nobody to ask");
    assert_eq!((failure.exit, failure.code.as_str()), (exit::CONFIG, "no-server"));
}

/// The command must not sound as if it had looked at the disks.
#[test]
fn no_answer_is_called_health() {
    for heard in [Answer, Nothing, NotAsked, OtherKey] {
        let checked = checked(&[&[Answer, heard]]);
        let said = format!("{}{}", checked.text(), checked.json()).to_lowercase();
        for word in ["health", "fine", "good", "well"] {
            assert!(!said.contains(word), "{word}: {said}");
        }
    }
}
