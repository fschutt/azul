//! Three servers, one log, and an entry that kills them.

use azlin_regbase::{DayStart, LogIndex, VoterId};

use crate::applyloop::{go_on, Applier, RunEnd};
use crate::crashloop::Stuck;
use crate::entry::EntryHash;
use crate::faults::{MetaFault, Poisoned};
use crate::guard::{Guard, LeftAlone, Taken};
use crate::preflight::{skip_preflight, Preflight, ServerReport};
use crate::testing::{log_of, place, server, signed, start, trust, Dice, Disk, Ledger, Row, NOW};

/// One server: its disk and its state last, the program does not.
struct Machine {
    id: VoterId,
    disk: Disk,
    state: Poisoned<Ledger>,
    release: &'static str,
}

impl Machine {
    fn new(id: u64, faults: &[MetaFault]) -> Machine {
        let id = server(id);
        Machine {
            id,
            disk: Disk::new(),
            state: Poisoned::new(Ledger::default(), id, faults),
            release: "1.0",
        }
    }

    fn start(&self) -> Guard<Disk, Disk> {
        start(&self.disk, self.state.applied(), self.release).expect("a start")
    }

    /// Starts the program again and again until it does not die any more. Says how it ended and how often it died.
    fn run(&mut self, log: &[Vec<u8>]) -> (RunEnd, usize) {
        let mut deaths = 0;
        loop {
            let mut guard = self.start();
            match go_on(&mut self.state, &mut guard, log) {
                RunEnd::Died { .. } => deaths += 1,
                end => return (end, deaths),
            }
            assert!(deaths < 10, "it dies for ever");
        }
    }

    fn report(&self) -> ServerReport {
        match self.start().stuck() {
            Some(left) => ServerReport::Stuck(left.at()),
            None => ServerReport::Running {
                applied: self.state.applied(),
            },
        }
    }

    fn rows(&self) -> &[Row] {
        &self.state.inner().rows
    }
}

fn ask(machines: &[Machine], index: u64) -> Preflight {
    let servers: Vec<VoterId> = machines.iter().map(|m| m.id).collect();
    let reports: Vec<_> = machines.iter().map(|m| (m.id, m.report())).collect();
    skip_preflight(
        place(),
        LogIndex::new(index),
        DayStart::of(NOW),
        &servers,
        &reports,
    )
}

const FIFTY: LogIndex = LogIndex::new(50);

#[test]
fn the_whole_story_with_three_voters() {
    let log = log_of(60);
    let faults = [MetaFault::PoisonEntry { index: FIFTY }];
    let mut machines: Vec<Machine> = (1..=3).map(|n| Machine::new(n, &faults)).collect();
    let stuck = Stuck {
        index: FIFTY,
        entry: EntryHash::of(b"entry 50"),
    };
    for machine in &mut machines {
        // the first death was not the first entry after a start, so it left no note; three with a note follow
        assert_eq!(
            machine.run(&log),
            (RunEnd::Stuck(LeftAlone::Stops(stuck)), 4)
        );
        assert_eq!(machine.state.applied(), LogIndex::new(49));
        assert_eq!(
            machine.run(&log),
            (RunEnd::Stuck(LeftAlone::Stops(stuck)), 0),
            "and it stays so"
        );
    }

    let Preflight::Yes { record, order } = ask(&machines, 50) else {
        panic!("all three are stuck at it");
    };
    let skip = signed(&record);
    for id in order {
        let machine = machines.iter().find(|m| m.id == id).expect("a server");
        let taken = machine.start().take_skip(skip.clone(), &trust(), NOW);
        assert_eq!(taken, Ok(Taken::Waits));
    }
    for machine in &mut machines {
        assert_eq!(machine.run(&log), (RunEnd::CaughtUp, 0));
        assert_eq!(machine.state.applied(), LogIndex::new(60));
        assert_eq!(
            machine.rows()[49],
            Row::PassedOver(FIFTY, stuck.entry),
            "that it was skipped is part of the state"
        );
    }
    assert_eq!(machines[0].rows(), machines[1].rows());
    assert_eq!(machines[0].rows(), machines[2].rows());
}

/// The entry kills one server only. The others have applied it, so there is no skip; that server needs a snapshot of theirs.
#[test]
fn an_entry_that_kills_one_server_is_not_skipped() {
    let log = log_of(60);
    let faults = [MetaFault::PoisonAtOne {
        index: FIFTY,
        server: server(3),
    }];
    let mut machines: Vec<Machine> = (1..=3).map(|n| Machine::new(n, &faults)).collect();
    for machine in &mut machines {
        machine.run(&log);
    }
    assert_eq!(
        ask(&machines, 50),
        Preflight::Applied {
            by: vec![server(1), server(2)]
        }
    );
    // a skip that is signed all the same is not taken by the two that have the entry
    let skip = signed(&crate::testing::record(50, b"entry 50"));
    assert_eq!(
        machines[0].start().take_skip(skip, &trust(), NOW),
        Ok(Taken::BehindUs {
            applied: LogIndex::new(60)
        })
    );
}

/// The way that needs no skip: the next release can apply the entry.
#[test]
fn a_new_release_goes_on_by_itself() {
    let log = log_of(60);
    let mut machine = Machine::new(1, &[MetaFault::PoisonEntry { index: FIFTY }]);
    assert!(matches!(machine.run(&log), (RunEnd::Stuck(_), 4)));
    machine.release = "1.1";
    machine.state.cure();
    assert_eq!(machine.run(&log), (RunEnd::CaughtUp, 0));
}

/// Two hundred groups with faults by chance. Whatever happens: nobody skips without the operator, and servers that caught up are equal.
#[test]
fn faults_are_types_for_the_simulator() {
    for seed in 0..200 {
        let mut dice = Dice::new(seed + 1);
        let last = 5 + dice.below(40);
        let log = log_of(last);
        let bad = LogIndex::new(1 + dice.below(last));
        let fault = if dice.below(2) == 0 {
            MetaFault::PoisonEntry { index: bad }
        } else {
            MetaFault::PoisonAtOne {
                index: bad,
                server: server(1 + dice.below(3)),
            }
        };
        let mut machines: Vec<Machine> = (1..=3).map(|n| Machine::new(n, &[fault])).collect();
        for machine in &mut machines {
            machine.run(&log);
            assert!(
                machine
                    .rows()
                    .iter()
                    .all(|row| matches!(row, Row::Applied(..))),
                "seed {seed}: skipped without a word of the operator"
            );
        }
        match (fault, ask(&machines, bad.get())) {
            (MetaFault::PoisonEntry { .. }, Preflight::Yes { record, order }) => {
                assert_eq!(order.len(), 3);
                for machine in &machines {
                    let taken = machine.start().take_skip(signed(&record), &trust(), NOW);
                    assert_eq!(taken, Ok(Taken::Waits), "seed {seed}");
                }
                for machine in &mut machines {
                    assert_eq!(machine.run(&log).0, RunEnd::CaughtUp, "seed {seed}");
                }
                assert_eq!(machines[0].rows(), machines[1].rows());
                assert_eq!(machines[0].rows(), machines[2].rows());
            }
            (MetaFault::PoisonAtOne { server: at, .. }, Preflight::Applied { by }) => {
                assert_eq!(by.len(), 2, "seed {seed}");
                assert!(!by.contains(&at));
            }
            (fault, answer) => panic!("seed {seed}: {fault:?} gave {answer:?}"),
        }
    }
}
