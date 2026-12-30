use super::*;

/// What a request of these tests does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Writes a row.
    Write(u32),
    /// Writes a row and then breaks a rule.
    HalfThenRule(u32),
    /// Writes a row and then panics, as a division by zero does.
    HalfThenPanic(u32),
    /// Passes only when row `n` is there.
    Needs(u32),
    /// The store does not answer.
    StoreFails,
}

/// Rows with savepoints, and how often each way out was taken.
#[derive(Debug, Default)]
struct Toy {
    rows: Vec<u32>,
    savepoint: Option<usize>,
    applied: u64,
    rolled_back: usize,
    tried: usize,
}

fn hash(rows: &[u32]) -> OutcomeHash {
    let bytes: Vec<u8> = rows.iter().flat_map(|row| row.to_be_bytes()).collect();
    OutcomeHash::of(&bytes)
}

impl Scratch for Toy {
    type Request = Ask;

    fn applied(&mut self) -> Result<LogIndex, ScratchFault> {
        Ok(LogIndex::new(self.applied))
    }

    fn savepoint(&mut self) -> Result<(), ScratchFault> {
        assert_eq!(self.savepoint, None, "one savepoint at a time");
        self.savepoint = Some(self.rows.len());
        Ok(())
    }

    fn try_apply(&mut self, request: &Ask) -> Result<OutcomeHash, ApplyFailure> {
        self.tried += 1;
        match request {
            Ask::Write(row) => self.rows.push(*row),
            Ask::HalfThenRule(row) => {
                self.rows.push(*row);
                return Err(ApplyFailure::Rule("half_is_not_enough"));
            }
            Ask::HalfThenPanic(row) => {
                self.rows.push(*row);
                panic!("this would stop the node");
            }
            Ask::Needs(row) if self.rows.contains(row) => {}
            Ask::Needs(_) => return Err(ApplyFailure::Rule("row_is_missing")),
            Ask::StoreFails => return Err(ApplyFailure::Store(ScratchFault("no answer".into()))),
        }
        Ok(hash(&self.rows))
    }

    fn rollback_to_savepoint(&mut self) -> Result<(), ScratchFault> {
        let to = self.savepoint.take().expect("a savepoint");
        self.rows.truncate(to);
        Ok(())
    }

    fn release_savepoint(&mut self) -> Result<(), ScratchFault> {
        self.savepoint.take().expect("a savepoint");
        Ok(())
    }

    fn rollback_all(&mut self) -> Result<(), ScratchFault> {
        self.rolled_back += 1;
        self.rows.clear();
        Ok(())
    }
}

const START: LogIndex = LogIndex::ZERO;

fn tried(batch: Vec<Ask>) -> DryRun<Ask> {
    let mut toy = Toy::default();
    let run = dry_run_batch(&mut toy, batch, START, &Unwind).expect("an answer");
    assert_eq!(toy.rolled_back, 1, "the scratch is rolled back once");
    run
}

fn places(run: &DryRun<Ask>) -> Vec<usize> {
    run.accepted.iter().map(|one| one.place).collect()
}

/// The whole reason for the dry run: the leader writes only what went through, so each server can apply all that stands in the log.
#[test]
fn an_entry_that_stops_the_node_is_not_written() {
    let run = tried(vec![
        Ask::Write(1),
        Ask::HalfThenPanic(2),
        Ask::HalfThenRule(3),
        Ask::Write(4),
    ]);
    let entry: Vec<Ask> = run.accepted.iter().map(|one| one.request.clone()).collect();
    assert_eq!(entry, [Ask::Write(1), Ask::Write(4)]);

    // three servers apply this entry without a net, and none of them stops
    for _ in 0..3 {
        let mut server = Toy::default();
        let outcomes: Vec<OutcomeHash> = entry
            .iter()
            .map(|request| server.try_apply(request).expect("it applies"))
            .collect();
        let expected: Vec<OutcomeHash> = run.accepted.iter().map(|one| one.outcome).collect();
        assert_eq!(compare_outcomes(&expected, &outcomes), Ok(()));
    }
}

#[test]
fn each_request_runs_under_its_own_savepoint() {
    let mut batch: Vec<Ask> = (0..10).map(Ask::Write).collect();
    batch[3] = Ask::HalfThenRule(77);
    batch[4] = Ask::Needs(77); // what the failed request wrote is gone
    batch[5] = Ask::Needs(2); // what an earlier one wrote is there
    let run = tried(batch);
    assert_eq!(places(&run), [0, 1, 2, 5, 6, 7, 8, 9]);
    assert_eq!(
        run.refused,
        [
            Refused {
                place: 3,
                why: RefusedWhy::Rule("half_is_not_enough")
            },
            Refused {
                place: 4,
                why: RefusedWhy::Rule("row_is_missing")
            },
        ]
    );
    // the last one stands on the rows of all that passed, and on no other
    assert_eq!(
        run.accepted.last().map(|one| one.outcome),
        Some(hash(&[0, 1, 2, 6, 7, 8, 9]))
    );
}

#[test]
fn a_failing_request_is_bad_request_and_the_rest_go_on() {
    let run = tried(vec![Ask::HalfThenRule(1), Ask::Write(2)]);
    assert_eq!(places(&run), [1]);
    let run = tried(vec![Ask::HalfThenRule(1); 5]);
    assert!(run.accepted.is_empty(), "the leader writes no entry");
    assert_eq!(run.refused.len(), 5);
}

/// "I could not read it" is no judgement about a request: nobody gets `bad_request` for a full disk.
#[test]
fn a_store_that_fails_refuses_nobody() {
    let mut toy = Toy::default();
    let batch = vec![Ask::HalfThenRule(1), Ask::StoreFails, Ask::Write(2)];
    let answer = dry_run_batch(&mut toy, batch, START, &Unwind);
    assert_eq!(
        answer,
        Err(DryRunError::Scratch(ScratchFault("no answer".into())))
    );
    assert_eq!(toy.rolled_back, 1, "rolled back after a failure as well");
    assert_eq!(toy.tried, 2, "and no request was tried after it");
}

#[test]
fn a_panic_in_apply_is_a_refusal() {
    let run = tried(vec![
        Ask::Write(1),
        Ask::HalfThenPanic(2),
        Ask::Needs(2),
        Ask::Write(3),
    ]);
    assert_eq!(places(&run), [0, 3], "the row of the panic is gone too");
    assert_eq!(
        run.refused.first(),
        Some(&Refused {
            place: 1,
            why: RefusedWhy::Panicked
        })
    );
}

/// The log holds entry 7, the leader's copy stands at 6. A request can pass on the older state and fail on the real one.
#[test]
fn a_dry_run_on_an_older_state_gives_no_answer() {
    let mut toy = Toy {
        applied: 6,
        ..Toy::default()
    };
    let answer = dry_run_batch(&mut toy, vec![Ask::Write(1)], LogIndex::new(7), &Unwind);
    assert_eq!(
        answer,
        Err(DryRunError::CopyIsBehind {
            copy: LogIndex::new(6),
            log: LogIndex::new(7)
        })
    );
    assert_eq!(toy.tried, 0);
}

#[test]
fn a_diverging_apply_is_caught() {
    let (a, b, c) = (hash(&[1]), hash(&[2]), hash(&[3]));
    assert_eq!(compare_outcomes(&[a, b], &[a, b]), Ok(()));
    assert_eq!(
        compare_outcomes(&[a, b], &[a, c]),
        Err(Divergence::Outcome { place: 1 })
    );
    assert_eq!(
        compare_outcomes(&[a, b], &[a]),
        Err(Divergence::Count {
            tried: 2,
            applied: 1
        })
    );
}

#[test]
fn a_batch_has_a_largest_size() {
    let mut toy = Toy::default();
    let batch = vec![Ask::Write(1); MAX_BATCH + 1];
    assert_eq!(
        dry_run_batch(&mut toy, batch, START, &Unwind),
        Err(DryRunError::TooBig {
            count: MAX_BATCH + 1
        })
    );
    assert_eq!(toy.tried, 0);
    assert_eq!(
        tried(vec![Ask::Write(1); MAX_BATCH]).accepted.len(),
        MAX_BATCH
    );
}
