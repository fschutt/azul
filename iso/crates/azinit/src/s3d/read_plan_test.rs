//! Whom a read asks, in clusters made up of answers alone.

use azlin_proto::placement::liveness::OutSet;
use azlin_proto::placement::{Placer, DATA_SHARDS};

use super::super::tests::three_dcs;
use super::*;

/// What a server does with a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Server {
    Has,
    HasNot,
    /// Its answer comes only when the time of the question runs out.
    Hangs,
}

/// How a read ended.
#[derive(Debug, PartialEq, Eq)]
struct Ended {
    found: BTreeSet<u8>,
    /// How often nothing came for a while.
    silences: usize,
    /// How often it had asked everybody and waited for one that hangs.
    waits: usize,
    asked: Vec<Question>,
}

fn view() -> Placed {
    Placed::new(three_dcs(), &OutSet::default())
}

fn plan(view: &Placed, pg: u32, enough: usize) -> ReadPlan {
    let placement = Placer::new(&three_dcs()).place(pg).unwrap();
    ReadPlan::new(view, pg, &placement, enough)
}

/// Reads with `plan` in a cluster in which `server` says what each one does.
fn read(mut plan: ReadPlan, server: impl Fn(Question) -> Server) -> Ended {
    let mut out = Ended {
        found: BTreeSet::new(),
        silences: 0,
        waits: 0,
        asked: Vec::new(),
    };
    let mut answers: VecDeque<Question> = VecDeque::new();
    let mut hang: VecDeque<Question> = VecDeque::new();
    loop {
        match plan.step() {
            Step::Ask(questions) => {
                assert!(!questions.is_empty());
                for question in questions {
                    out.asked.push(question);
                    match server(question) {
                        Server::Has | Server::HasNot => answers.push_back(question),
                        Server::Hangs => hang.push_back(question),
                    }
                }
            }
            Step::Wait(patience) => {
                if let Some(question) = answers.pop_front() {
                    let heard = match server(question) {
                        Server::Has => {
                            out.found.insert(question.pos);
                            Heard::Found
                        }
                        Server::HasNot | Server::Hangs => Heard::NotThere,
                    };
                    plan.answered(question, heard);
                    continue;
                }
                match patience {
                    Patience::Silence => {
                        out.silences += 1;
                        assert!(out.silences < 100, "it does not end");
                        plan.silent();
                    }
                    Patience::Answer => {
                        out.waits += 1;
                        let late = hang.pop_front().expect("it waits for nobody");
                        plan.answered(late, Heard::NotThere);
                    }
                }
            }
            Step::Enough | Step::GivenUp => break,
        }
    }
    let mut once: Vec<(u8, ServerId)> = out.asked.iter().map(|q| (q.pos, q.server)).collect();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), out.asked.len(), "a server was asked twice");
    out
}

/// The home of position `a` hangs, position `d` is missing there, `b` and `c` are lost. The shards of `a` and `d` lie on
/// other servers, `e` and `f` at home. RED when the others are asked for `a` only after its home has given up: that
/// takes up to 30 seconds, and everybody else has answered long before.
#[test]
fn a_home_that_hangs_while_others_fail_fast_does_not_hold_up_its_shard() {
    let view = view();
    for pg in 0..64 {
        let order = view.read_order(pg);
        let [a, b, c, d, ..] = order[..] else {
            panic!("setup: six positions");
        };
        let ended = read(plan(&view, pg, DATA_SHARDS), |q| match q.seat {
            Seat::First if q.pos == a => Server::Hangs,
            Seat::First if [b, c, d].contains(&q.pos) => Server::HasNot,
            Seat::First => Server::Has,
            Seat::Elsewhere if [a, d].contains(&q.pos) => Server::Has,
            Seat::Elsewhere => Server::HasNot,
        });
        assert_eq!(ended.found.len(), DATA_SHARDS, "group {pg}");
        assert_eq!((ended.silences, ended.waits), (1, 0), "group {pg}");
    }
}

/// Every server does something else for every position, by chance. A read finds enough exactly when enough shards are on
/// servers that answer, and then it never waits for one that hangs. RED when somebody is left out, asked twice, or
/// waited for although others were not asked yet.
#[test]
fn whatever_the_servers_do_a_read_finds_what_can_be_found() {
    let view = view();
    let (mut enough, mut too_few) = (0, 0);
    for case in 0..4_000u32 {
        let pg = case % 64;
        // from almost nothing to almost everything
        let has = (case % 10 + 1) as u8;
        let server = |pos: u8, server: ServerId| {
            let mut hash = blake3::Hasher::new();
            hash.update(&case.to_le_bytes());
            hash.update(&[pos]);
            hash.update(&server.to_le_bytes());
            let dice = hash.finalize().as_bytes()[0];
            if dice % 24 < has {
                Server::Has
            } else if dice % 3 == 0 {
                Server::Hangs
            } else {
                Server::HasNot
            }
        };
        let somebody = |pos: &u8| (1..=9).any(|s| server(*pos, s) == Server::Has);
        let there = (0..SHARDS as u8).filter(somebody).count();
        let ended = read(plan(&view, pg, DATA_SHARDS), |q| server(q.pos, q.server));
        if there >= DATA_SHARDS {
            enough += 1;
            assert!(ended.found.len() >= DATA_SHARDS, "case {case}");
            assert_eq!(ended.waits, 0, "case {case}");
        } else {
            too_few += 1;
            assert_eq!(ended.found.len(), there, "case {case}");
            for pos in (0..SHARDS as u8).filter(|pos| !ended.found.contains(pos)) {
                let asked = ended.asked.iter().filter(|q| q.pos == pos).count();
                assert_eq!(asked, 9, "case {case}: all were asked for {pos}");
            }
        }
    }
    assert!(enough > 100 && too_few > 100, "{enough} and {too_few}");
}

/// Four shards come from the first servers, one of them is missing there, and nobody is slow. RED when a healthy read
/// goes to other servers.
#[test]
fn as_long_as_the_first_servers_can_give_enough_nobody_else_is_asked() {
    let view = view();
    for pg in 0..64 {
        let missing = view.read_order(pg)[0];
        let ended = read(plan(&view, pg, DATA_SHARDS), |q| {
            if q.pos == missing {
                Server::HasNot
            } else {
                Server::Has
            }
        });
        assert_eq!(ended.found.len(), DATA_SHARDS);
        assert!(ended.asked.iter().all(|q| q.seat == Seat::First));
        assert_eq!((ended.silences, ended.waits), (0, 0));
    }
}
