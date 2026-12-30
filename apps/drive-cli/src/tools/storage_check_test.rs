use std::{cell::Cell, collections::VecDeque, rc::Rc};

use azlin_contract::silent::Heard::{Answer, NoProof, NotAsked, Nothing};

use super::*;

/// Servers that answer by a plan: one row for each round, and the last row goes on for ever.
struct Plan(VecDeque<Vec<Heard>>);

impl Plan {
    fn new(rounds: &[&[Heard]]) -> Plan {
        Plan(rounds.iter().map(|round| round.to_vec()).collect())
    }
}

impl Asks for Plan {
    fn ask(&mut self, _longest: Duration) -> Result<BTreeMap<String, Heard>, Failure> {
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
    let checked = checked(&[&[Answer, Nothing, NoProof]]);
    assert_eq!((checked.exit(), checked.code()), (exit::TRY_LATER, "server-silent"));
    assert_eq!(
        checked.text(),
        "2 of 3 storage servers silent\n  server 1: answers\n  server 2: silent\n  server 3: does not prove who it is\n"
    );
    let states: Vec<Value> = checked.json()["servers"].as_array().expect("a list").iter().map(|one| one["state"].clone()).collect();
    assert_eq!(states, ["answers", "silent", "no-proof"]);
}

/// Without a network no server is called silent, in the text and in the words for scripts.
#[test]
fn a_computer_without_a_network_blames_no_server() {
    for (heard, code) in [(NotAsked, "no-network"), (Nothing, "nobody-answers"), (NoProof, "nobody-proves")] {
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

/// All servers got an update, and this azdrive did not. "It is off" would send the person the wrong way.
#[test]
fn who_answers_without_a_proof_is_not_called_off() {
    for heard in [vec![NoProof], vec![NoProof, Nothing]] {
        let text = checked(&[&heard]).text();
        assert!(text.contains("update it"), "{text}");
        assert!(!text.contains("is off") && !text.contains("are off"), "{text}");
    }
}

/// The third server has only an IPv6 address, and the network has only IPv4.
#[test]
fn a_server_that_was_never_asked_did_not_answer_now_and_then() {
    let checked = checked(&[&[Answer, Answer, NotAsked]]);
    assert_eq!((checked.exit(), checked.code()), (exit::TRY_LATER, "not-all-asked"));
    let text = checked.text();
    assert!(text.starts_with("2 of 3 storage servers answer. The questions to the others did not leave this computer"), "{text}");
    assert!(text.ends_with("  server 3: not asked\n"), "{text}");
}

/// Two servers, of which the second takes every connection and then hangs, so each round lasts as long as it may.
struct Hangs(Rc<Cell<Duration>>);

impl Asks for Hangs {
    fn ask(&mut self, longest: Duration) -> Result<BTreeMap<String, Heard>, Failure> {
        self.0.set(self.0.get() + longest);
        Ok(BTreeMap::from([("server 1".to_string(), Answer), ("server 2".to_string(), Nothing)]))
    }
}

struct Shared(Rc<Cell<Duration>>);

impl Pauses for Shared {
    fn now(&self) -> Duration {
        self.0.get()
    }

    fn wait(&mut self, time: Duration) {
        self.0.set(self.0.get() + time);
    }
}

#[test]
fn a_server_that_hangs_is_named_too() {
    let time = Rc::new(Cell::new(Duration::ZERO));
    let checked = check(&mut Hangs(Rc::clone(&time)), &mut Shared(time)).expect("servers are known");
    assert_eq!((checked.rounds, checked.code()), (2, "server-silent"));
}

#[test]
fn no_known_server_is_a_matter_of_the_login() {
    let failure = check(&mut Plan::new(&[&[]]), &mut Still::default()).expect_err("nobody to ask");
    assert_eq!((failure.exit, failure.code.as_str()), (exit::CONFIG, "no-server"));
}

/// The command must not sound as if it had looked at the disks.
#[test]
fn no_answer_is_called_health() {
    for heard in [Answer, Nothing, NotAsked, NoProof] {
        let checked = checked(&[&[Answer, heard]]);
        let said = format!("{}{}", checked.text(), checked.json()).to_lowercase();
        for word in ["health", "fine", "good", "well"] {
            assert!(!said.contains(word), "{word}: {said}");
        }
    }
}
