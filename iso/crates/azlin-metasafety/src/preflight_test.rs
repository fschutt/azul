use super::*;
use crate::testing::{place, server, NOW};

const FIFTY: LogIndex = LogIndex::new(50);

fn stuck_at(index: u64, entry: &[u8]) -> ServerReport {
    ServerReport::Stuck(Stuck {
        index: LogIndex::new(index),
        entry: EntryHash::of(entry),
    })
}

fn running(applied: u64) -> ServerReport {
    ServerReport::Running {
        applied: LogIndex::new(applied),
    }
}

/// Servers 1, 2, 3 with these reports.
fn ask(reports: [ServerReport; 3]) -> Preflight {
    let servers = [server(1), server(2), server(3)];
    let reports: Vec<_> = servers.into_iter().zip(reports).collect();
    skip_preflight(place(), FIFTY, DayStart::of(NOW), &servers, &reports)
}

#[test]
fn preflight_refuses_what_would_fork_the_group() {
    let stuck = stuck_at(50, b"x");
    assert_eq!(
        ask([stuck, running(50), stuck]),
        Preflight::Applied {
            by: vec![server(2)]
        },
        "server 2 has the effect of the entry"
    );
    assert_eq!(
        ask([stuck, running(73), stuck_at(60, b"y")]),
        Preflight::Applied {
            by: vec![server(2), server(3)]
        },
        "who is stuck at 60 has applied 50"
    );
    assert_eq!(
        ask([stuck, ServerReport::NoAnswer, stuck]),
        Preflight::NoAnswer {
            from: vec![server(2)]
        }
    );
    assert_eq!(
        ask([stuck, stuck_at(50, b"y"), stuck]),
        Preflight::DifferentEntries {
            at: vec![server(1), server(2), server(3)]
        }
    );
    assert_eq!(
        ask([running(49), running(49), running(12)]),
        Preflight::NobodyIsStuck
    );
}

#[test]
fn a_server_that_nobody_asked_is_no_yes() {
    let servers = [server(1), server(2)];
    let one = [(server(1), stuck_at(50, b"x"))];
    let day = DayStart::of(NOW);
    assert_eq!(
        skip_preflight(place(), FIFTY, day, &servers, &one),
        Preflight::NoAnswer {
            from: vec![server(2)]
        }
    );
    // two answers of one server: one of them is wrong, and nobody knows which
    let two = [
        (server(1), stuck_at(50, b"x")),
        (server(2), stuck_at(50, b"x")),
        (server(2), running(70)),
    ];
    assert_eq!(
        skip_preflight(place(), FIFTY, day, &servers, &two),
        Preflight::NoAnswer {
            from: vec![server(2)]
        }
    );
}

/// Server 3 is still at entry 12. It gets the skip before the two that wait for it, so that it never tries the entry.
#[test]
fn whoever_is_still_before_the_entry_gets_the_skip_first() {
    let stuck = stuck_at(50, b"x");
    let Preflight::Yes { record, order } = ask([stuck, stuck, running(12)]) else {
        panic!("it may be skipped");
    };
    assert_eq!(order, [server(3), server(1), server(2)]);
    assert_eq!(record.index, FIFTY);
    assert_eq!(record.entry, EntryHash::of(b"x"));
    assert_eq!(record.place, place());
    assert_eq!(
        ask([stuck, stuck, stuck_at(20, b"z")]),
        Preflight::Yes {
            record,
            order: vec![server(3), server(1), server(2)]
        },
        "one that is stuck earlier still is before it too"
    );
}
