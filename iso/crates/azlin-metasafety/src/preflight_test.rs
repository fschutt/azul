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

fn at_fifty(entry: &[u8]) -> Stuck {
    Stuck {
        index: FIFTY,
        entry: EntryHash::of(entry),
    }
}

/// Servers 1 and 2 took the skip, server 3 was away and is stuck now. The second run finishes the work.
#[test]
fn a_second_run_reaches_the_server_that_was_away() {
    let stuck = stuck_at(50, b"x");
    let over = ServerReport::PassedOver(at_fifty(b"x"));
    let waits = ServerReport::SkipWaits(at_fifty(b"x"));
    for has_it in [over, waits] {
        let Preflight::Yes { record, order } = ask([over, has_it, stuck]) else {
            panic!("it goes on");
        };
        assert_eq!(order, [server(3)]);
        assert_eq!(record.entry, EntryHash::of(b"x"));
    }
    // Nobody is stuck any more, but server 3 would try the entry when it comes to it.
    let Preflight::Yes { order, .. } = ask([over, waits, running(12)]) else {
        panic!("it goes on");
    };
    assert_eq!(order, [server(3)]);
    assert_eq!(ask([over, waits, over]), Preflight::Done);
}

#[test]
fn a_skip_that_one_has_does_not_hide_a_fault() {
    let over = ServerReport::PassedOver(at_fifty(b"x"));
    let by = vec![server(2)];
    let applied = ask([over, running(60), stuck_at(50, b"x")]);
    assert_eq!(applied, Preflight::Applied { by });
    let from = vec![server(3)];
    let silent = ask([over, over, ServerReport::NoAnswer]);
    assert_eq!(silent, Preflight::NoAnswer { from });
    let at = vec![server(1), server(3)];
    let different = ask([over, running(12), stuck_at(50, b"y")]);
    assert_eq!(different, Preflight::DifferentEntries { at });
    // a word about entry 51 is no answer to a question about entry 50
    let other = ServerReport::SkipWaits(Stuck {
        index: LogIndex::new(51),
        entry: EntryHash::of(b"x"),
    });
    let from = vec![server(1)];
    let stuck = stuck_at(50, b"x");
    let not_asked = ask([other, stuck, stuck]);
    assert_eq!(not_asked, Preflight::NoAnswer { from });
}

fn ask_again(reports: [ServerReport; 3]) -> RetryPreflight {
    let servers = [server(1), server(2), server(3)];
    let reports: Vec<_> = servers.into_iter().zip(reports).collect();
    retry_preflight(FIFTY, &servers, &reports)
}

#[test]
fn who_applied_the_entry_is_no_hindrance_to_a_new_try() {
    let stuck = stuck_at(50, b"x");
    let entry = EntryHash::of(b"x");
    let order = vec![server(1), server(3)];
    let again = ask_again([stuck, running(80), stuck]);
    assert_eq!(again, RetryPreflight::Yes { entry, order });
    let order = vec![server(2)];
    let again = ask_again([running(12), stuck, stuck_at(60, b"z")]);
    assert_eq!(again, RetryPreflight::Yes { entry, order });
    let nobody = ask_again([running(12), running(49), running(50)]);
    assert_eq!(nobody, RetryPreflight::NobodyIsStuck);
}

/// Server 1 has passed the entry over. If server 3 now applied it, both would have different states.
#[test]
fn an_entry_that_one_passed_over_is_not_tried_again() {
    let stuck = stuck_at(50, b"x");
    for has_it in [
        ServerReport::PassedOver(at_fifty(b"x")),
        ServerReport::SkipWaits(at_fifty(b"x")),
    ] {
        let by = vec![server(1)];
        let again = ask_again([has_it, ServerReport::NoAnswer, stuck]);
        assert_eq!(again, RetryPreflight::PassedOver { by });
    }
    let from = vec![server(2)];
    let again = ask_again([stuck, ServerReport::NoAnswer, stuck]);
    assert_eq!(again, RetryPreflight::NoAnswer { from });
    let at = vec![server(1), server(2)];
    let again = ask_again([stuck, stuck_at(50, b"y"), running(12)]);
    assert_eq!(again, RetryPreflight::DifferentEntries { at });
}
