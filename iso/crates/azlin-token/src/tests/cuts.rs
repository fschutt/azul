//! The cut matrix (RF16, ARCH28-AR1-8): an operation is run once clean to count its requests,
//! then once per request and per way a request can be cut (`sqlite_db::How`: the database fails
//! it, its answer is lost, it never arrives), each on a fresh world; after every cut the
//! operation is asked again as its caller does (the provider's redelivery, the app's retry, the
//! tick's next run) on a clean transport. What must hold is asserted after the cut and after the
//! redo, and what the operation counts (rows of both sides of a pair, pool slots and handoffs)
//! must be, at the end of the redo, what the clean run left. A finding's own test cuts the place
//! its reviewer thought of; this cuts every request, and the places nobody thought of fail too.
//!
//! Registered by name: `ar1_gate_every_listed_operation_has_a_cut_test` finds every operation
//! the registry lists as the first argument of an `every_cut(` call.

use crate::sqlite_db::{How, Sqlite};

/// What a matrix ran: the requests of the operation and the runs it made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ran {
    /// The requests the clean run sent.
    pub requests: usize,
    /// The cut runs: three per request.
    pub runs: usize,
}

/// Runs the operation `name` through every cut (see the module).
///
/// - `world`: a fresh database and whatever the operation needs of it (its service, its rows).
///   Built again for every run, and nothing it does is counted as a request of the operation.
/// - `op`: the operation, once. `Ok` when it said it was done; what it says after a cut is not
///   asserted, only what the cut left (`holds`) and what the redo reaches.
/// - `redo`: the operation asked again by the one who asked it, on a clean transport. `Ok` when
///   it reached the end the clean run did (done, or the first answer again); `Err(why)` when
///   it did not.
/// - `holds`: what is true in every state the operation can be left in, after the cut and after
///   the redo (no half-written pair, no row without its marker, no grant without its record).
/// - `conserved`: what the operation counts (rows of both sides of a pair, slots and handoffs),
///   as one text; the redo must leave the clean run's.
///
/// Not vacuous: the clean run must send at least two requests, and every cut must have fired.
pub(crate) fn every_cut<W>(
    name: &'static str,
    world: impl Fn() -> (Sqlite, W),
    op: impl Fn(&Sqlite, &W) -> Result<(), String>,
    redo: impl Fn(&Sqlite, &W) -> Result<(), String>,
    holds: impl Fn(&Sqlite, &W) -> Result<(), String>,
    conserved: impl Fn(&Sqlite, &W) -> String,
) -> Ran {
    // the clean run: the requests the operation sends, and the state it leaves
    let (db, w) = world();
    let before = db.requests();
    op(&db, &w).unwrap_or_else(|e| panic!("{name}: the clean run does not finish: {e}"));
    let requests = db.requests() - before;
    holds(&db, &w).unwrap_or_else(|e| panic!("{name}: the clean run breaks what must hold: {e}"));
    let clean = conserved(&db, &w);
    assert!(
        requests >= 2,
        "{name}: an operation of {requests} request(s) is no matrix - it cuts nothing a retry could not repeat"
    );
    let mut runs = 0;
    for at in 1..=requests {
        for how in How::ALL {
            let (db, w) = world();
            db.cut_request(at, how);
            let first = op(&db, &w);
            assert_eq!(
                db.fired(),
                vec![how],
                "{name}: the cut of request {at} ({how:?}) never fired: the operation sent fewer than {at} requests (it said {first:?})"
            );
            holds(&db, &w).unwrap_or_else(|e| {
                panic!("{name}: after request {at} of {requests} was cut ({how:?}; the operation said {first:?}): {e}")
            });
            redo(&db, &w).unwrap_or_else(|e| {
                panic!("{name}: asked again after request {at} of {requests} was cut ({how:?}; the operation said {first:?}), it does not finish: {e}")
            });
            holds(&db, &w).unwrap_or_else(|e| {
                panic!("{name}: after the redo of request {at} ({how:?}): {e}")
            });
            assert_eq!(
                conserved(&db, &w),
                clean,
                "{name}: after the redo of request {at} ({how:?}) the counts are not the clean run's"
            );
            runs += 1;
        }
    }
    assert_eq!(runs, requests * How::ALL.len(), "{name}: every cut ran");
    Ran { requests, runs }
}

/// Runs the operation `op` until each of its requests in turn, where its run dies: no request of it
/// arrives any more, and nothing is cleaned up. `later` is what goes on without the one who asked
/// (the tick, over time); after it the state is the one a run that lived leaves.
/// Only a death before anything of the operation was written may leave the state as it was.
pub(crate) fn every_death<W>(
    name: &'static str,
    world: impl Fn() -> (Sqlite, W),
    op: impl Fn(&W),
    later: impl Fn(&W),
    conserved: impl Fn(&Sqlite, &W) -> String,
) -> Ran {
    let (db, w) = world();
    let untouched = {
        let (db, w) = world();
        later(&w);
        conserved(&db, &w)
    };
    let before = db.requests();
    op(&w);
    let requests = db.requests() - before;
    later(&w);
    let clean = conserved(&db, &w);
    assert!(requests >= 2, "{name}: {requests} request(s)");
    let mut begun = false;
    for at in 1..=requests {
        let (db, w) = world();
        db.dies_at(at);
        op(&w);
        db.revive();
        later(&w);
        let left = conserved(&db, &w);
        // once something of it was written, every later death ends as the whole run does
        assert!(
            left == clean || (!begun && left == untouched),
            "{name}: dead at request {at} of {requests}:\n  left  {left}\n  clean {clean}"
        );
        begun |= left != untouched;
    }
    Ran {
        requests,
        runs: requests,
    }
}

/// The matrix itself, proved on a toy operation (a pair written as two statements): a matrix
/// that cannot fail is no oracle (K13). The pair `a`, `b` must be whole or absent in every state.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::ready;
    use azlin_proto::hrana::{Client, Stmt, Tx};

    fn toy() -> (Sqlite, Client<Sqlite>) {
        let db = Sqlite::new();
        db.exec("create table pair(side text primary key, done integer not null)");
        let client = Client::new(db.clone(), "http://127.0.0.1:1", None);
        (db, client)
    }

    /// Both sides or neither.
    fn whole(db: &Sqlite, _: &Client<Sqlite>) -> Result<(), String> {
        match db.count("from pair") {
            0 | 2 => Ok(()),
            n => Err(format!("{n} of the pair's 2 rows")),
        }
    }

    fn pair() -> [Stmt; 2] {
        [
            Stmt::new(
                "insert or ignore into pair(side, done) values('a', 1)",
                vec![],
            ),
            Stmt::new(
                "insert or ignore into pair(side, done) values('b', 1)",
                vec![],
            ),
        ]
    }

    async fn read(c: &Client<Sqlite>) -> Result<(), String> {
        c.query("select count(*) as n from pair", vec![])
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// One transaction: the pair is whole whatever is cut, and the redo adds nothing twice.
    #[test]
    fn a_pair_written_in_one_transaction_survives_every_cut() {
        let op = |_: &Sqlite, c: &Client<Sqlite>| -> Result<(), String> {
            ready(read(c))?;
            let mut tx = Tx::new();
            tx.extend(pair());
            ready(c.commit(&tx)).map(|_| ()).map_err(|e| e.to_string())
        };
        let ran = every_cut("toy_pair_in_one_tx", toy, op, op, whole, |db, _| {
            db.count("from pair").to_string()
        });
        assert_eq!(
            ran,
            Ran {
                requests: 2,
                runs: 6
            }
        );
    }

    /// The same pair as two independent statements of one pipeline is NOT whole when the last is
    /// cut: the matrix finds it, as it must for an operation like `shares::create` was.
    #[test]
    #[should_panic(expected = "1 of the pair's 2 rows")]
    fn a_pair_written_as_independent_statements_is_caught_by_the_matrix() {
        let op = |_: &Sqlite, c: &Client<Sqlite>| -> Result<(), String> {
            ready(read(c))?;
            ready(c.execute_many(&pair()))
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        every_cut("toy_pair_as_two_statements", toy, op, op, whole, |db, _| {
            db.count("from pair").to_string()
        });
    }

    /// An operation of one request cuts nothing a retry could not repeat: refused, not passed.
    #[test]
    #[should_panic(expected = "is no matrix")]
    fn an_operation_of_one_request_is_no_matrix() {
        let op = |_: &Sqlite, c: &Client<Sqlite>| -> Result<(), String> { ready(read(c)) };
        every_cut("toy_one_request", toy, op, op, whole, |_, _| String::new());
    }
}
